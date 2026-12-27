//! Content-Addressable Storage (CAS) Content Cache with ref-counting, atomic writes,
//! and lifecycle tracking (ADR-010 Section 6.3, 6.4, 9).

use crate::quota::{QuotaDomain, QuotaManager};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use uee_core::UeeError;
use uuid::Uuid;

/// Content cache item lifecycle states per ADR-010 Section 9.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContentLifecycleState {
    Requested,
    Downloading,
    Temporary,
    Validating,
    Committed,
    Available,
    Expired,
    Evicted,
    Failed,
    Cancelled,
    Corrupted,
}

impl ContentLifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            ContentLifecycleState::Requested => "REQUESTED",
            ContentLifecycleState::Downloading => "DOWNLOADING",
            ContentLifecycleState::Temporary => "TEMPORARY",
            ContentLifecycleState::Validating => "VALIDATING",
            ContentLifecycleState::Committed => "COMMITTED",
            ContentLifecycleState::Available => "AVAILABLE",
            ContentLifecycleState::Expired => "EXPIRED",
            ContentLifecycleState::Evicted => "EVICTED",
            ContentLifecycleState::Failed => "FAILED",
            ContentLifecycleState::Cancelled => "CANCELLED",
            ContentLifecycleState::Corrupted => "CORRUPTED",
        }
    }
}

/// Metadata record for a stored content object in `content_objects`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentObjectRecord {
    pub hash: String,
    pub storage_path: String,
    pub content_type: String,
    pub size: u64,
    pub state: ContentLifecycleState,
    pub ref_count: u64,
    pub created_at: i64,
    pub last_accessed_at: i64,
}

/// CAS content cache store (`content-cache/sha256/ab/cd/{hash}`).
#[derive(Clone)]
pub struct ContentCacheStore {
    pool: SqlitePool,
    content_dir: PathBuf,
    quotas: QuotaManager,
}

impl ContentCacheStore {
    pub fn new(
        pool: SqlitePool,
        content_cache_dir: impl Into<PathBuf>,
        quotas: QuotaManager,
    ) -> Self {
        Self {
            pool,
            content_dir: content_cache_dir.into(),
            quotas,
        }
    }

    /// Computes the CAS filesystem path `content-cache/sha256/ab/cd/{hash}`.
    pub fn cas_path(&self, hash: &str) -> Result<PathBuf, UeeError> {
        if hash.len() < 4 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(UeeError::Validation(format!(
                "Invalid SHA-256 hex digest: '{hash}'"
            )));
        }
        Ok(self
            .content_dir
            .join("sha256")
            .join(&hash[0..2])
            .join(&hash[2..4])
            .join(hash))
    }

    /// Stores `data` using the atomic pipeline:
    /// temp file -> flush -> SHA-256 hash & size check -> rename to CAS -> DB commit.
    /// Enforces namespace ownership via `content_references` and reference counting.
    pub async fn put(
        &self,
        namespace: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<ContentObjectRecord, UeeError> {
        let size = data.len() as u64;
        self.quotas
            .check_and_reserve(namespace, QuotaDomain::ContentCache, size)
            .await?;

        let tmp_dir = self.content_dir.join(".tmp");
        tokio::fs::create_dir_all(&tmp_dir)
            .await
            .map_err(|e| UeeError::Internal(format!("Failed creating CAS tmp dir: {e}")))?;
        let tmp_path = tmp_dir.join(format!("{}.part", Uuid::new_v4()));

        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp_path)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed creating CAS temp file: {e}")))?;
            file.write_all(data)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed writing CAS temp file: {e}")))?;
            file.flush()
                .await
                .map_err(|e| UeeError::Internal(format!("Failed flushing CAS temp file: {e}")))?;
            drop(file);

            let mut hasher = Sha256::new();
            hasher.update(data);
            let hash = hex::encode(hasher.finalize());
            let final_path = self.cas_path(&hash)?;

            if let Some(parent) = final_path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| UeeError::Internal(format!("Failed creating CAS shard dir: {e}")))?;
            }

            if !final_path.exists() {
                tokio::fs::rename(&tmp_path, &final_path)
                    .await
                    .map_err(|e| UeeError::Internal(format!("Failed renaming CAS temp file: {e}")))?;
            } else {
                let _ = tokio::fs::remove_file(&tmp_path).await;
            }

            Ok::<(String, PathBuf), UeeError>((hash, final_path))
        }
        .await;

        let (hash, final_path) = match write_result {
            Ok(v) => v,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                let _ = self
                    .quotas
                    .release(namespace, QuotaDomain::ContentCache, size)
                    .await;
                return Err(e);
            }
        };

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| UeeError::Internal(format!("CAS commit tx start failed: {e}")))?;

        let already_referenced: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM content_references WHERE namespace = ?1 AND hash = ?2",
        )
        .bind(namespace)
        .bind(&hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        let path_str = final_path.to_string_lossy().to_string();
        sqlx::query(
            r#"
            INSERT INTO content_objects
                (hash, storage_path, content_type, size, state, ref_count, created_at, last_accessed_at)
            VALUES (?1, ?2, ?3, ?4, ?5, 0, unixepoch(), unixepoch())
            ON CONFLICT(hash) DO UPDATE SET
                last_accessed_at = unixepoch(),
                state = 'AVAILABLE'
            "#,
        )
        .bind(&hash)
        .bind(&path_str)
        .bind(content_type)
        .bind(size as i64)
        .bind(ContentLifecycleState::Available.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| UeeError::Internal(format!("CAS object upsert failed: {e}")))?;

        if already_referenced.is_none() {
            sqlx::query(
                "INSERT INTO content_references (namespace, hash, created_at) VALUES (?1, ?2, unixepoch())",
            )
            .bind(namespace)
            .bind(&hash)
            .execute(&mut *tx)
            .await
            .map_err(|e| UeeError::Internal(format!("CAS ref insert failed: {e}")))?;

            sqlx::query("UPDATE content_objects SET ref_count = ref_count + 1 WHERE hash = ?1")
                .bind(&hash)
                .execute(&mut *tx)
                .await
                .map_err(|e| UeeError::Internal(format!("CAS ref_count inc failed: {e}")))?;
        } else {
            // Duplicate put by same namespace: refund the extra reservation
            let _ = self
                .quotas
                .release(namespace, QuotaDomain::ContentCache, size)
                .await;
        }

        tx.commit()
            .await
            .map_err(|e| UeeError::Internal(format!("CAS commit failed: {e}")))?;

        self.get_metadata(&hash)
            .await?
            .ok_or_else(|| UeeError::Internal("CAS object missing immediately after commit".into()))
    }

    /// Reads content bytes only if `namespace` owns a reference to `hash` (prevents cross-namespace leakage).
    pub async fn get(
        &self,
        namespace: &str,
        hash: &str,
    ) -> Result<Option<(ContentObjectRecord, Vec<u8>)>, UeeError> {
        let has_ref: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM content_references WHERE namespace = ?1 AND hash = ?2",
        )
        .bind(namespace)
        .bind(hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("CAS ref check failed: {e}")))?;

        if has_ref.is_none() {
            return Ok(None);
        }

        let Some(meta) = self.get_metadata(hash).await? else {
            return Ok(None);
        };

        let bytes = tokio::fs::read(&meta.storage_path)
            .await
            .map_err(|e| UeeError::Internal(format!("CAS blob read failed: {e}")))?;

        let _ = sqlx::query("UPDATE content_objects SET last_accessed_at = unixepoch() WHERE hash = ?1")
            .bind(hash)
            .execute(&self.pool)
            .await;

        Ok(Some((meta, bytes)))
    }

    /// Releases `namespace`'s reference to `hash`. Deletes the physical blob when `ref_count` hits 0.
    /// Returns `true` if the physical blob was deleted.
    pub async fn release(&self, namespace: &str, hash: &str) -> Result<bool, UeeError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| UeeError::Internal(format!("CAS release tx start failed: {e}")))?;

        let del = sqlx::query("DELETE FROM content_references WHERE namespace = ?1 AND hash = ?2")
            .bind(namespace)
            .bind(hash)
            .execute(&mut *tx)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        if del.rows_affected() == 0 {
            tx.commit().await.map_err(|e| UeeError::Internal(e.to_string()))?;
            return Ok(false);
        }

        let row = sqlx::query("SELECT storage_path, size, ref_count FROM content_objects WHERE hash = ?1")
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        let mut deleted_blob = false;
        if let Some(r) = row {
            let size = r.get::<i64, _>("size").max(0) as u64;
            let ref_count = r.get::<i64, _>("ref_count");
            let new_count = (ref_count - 1).max(0);
            let storage_path: String = r.get("storage_path");

            if new_count == 0 {
                sqlx::query("DELETE FROM content_objects WHERE hash = ?1")
                    .bind(hash)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                deleted_blob = true;
                tx.commit().await.map_err(|e| UeeError::Internal(e.to_string()))?;
                let _ = tokio::fs::remove_file(&storage_path).await;
            } else {
                sqlx::query("UPDATE content_objects SET ref_count = ?2 WHERE hash = ?1")
                    .bind(hash)
                    .bind(new_count)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                tx.commit().await.map_err(|e| UeeError::Internal(e.to_string()))?;
            }

            let _ = self
                .quotas
                .release(namespace, QuotaDomain::ContentCache, size)
                .await;
        } else {
            tx.commit().await.map_err(|e| UeeError::Internal(e.to_string()))?;
        }

        Ok(deleted_blob)
    }

    /// Evicts least-recently-used unreferenced or `EXPIRED` objects up to `target_free_bytes`.
    pub async fn evict_lru(&self, target_free_bytes: u64) -> Result<u64, UeeError> {
        let rows = sqlx::query(
            r#"
            SELECT hash, storage_path, size
            FROM content_objects
            WHERE ref_count <= 0 OR state = 'EXPIRED'
            ORDER BY last_accessed_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("CAS evict_lru query failed: {e}")))?;

        let mut freed = 0u64;
        for r in rows {
            if freed >= target_free_bytes {
                break;
            }
            let hash: String = r.get("hash");
            let path: String = r.get("storage_path");
            let size = r.get::<i64, _>("size").max(0) as u64;

            sqlx::query("DELETE FROM content_references WHERE hash = ?1")
                .bind(&hash)
                .execute(&self.pool)
                .await
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            sqlx::query("DELETE FROM content_objects WHERE hash = ?1")
                .bind(&hash)
                .execute(&self.pool)
                .await
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            let _ = tokio::fs::remove_file(&path).await;
            freed += size;
        }
        Ok(freed)
    }

    pub async fn get_metadata(&self, hash: &str) -> Result<Option<ContentObjectRecord>, UeeError> {
        let row = sqlx::query(
            r#"
            SELECT hash, storage_path, content_type, size, state, ref_count, created_at, last_accessed_at
            FROM content_objects
            WHERE hash = ?1
            "#,
        )
        .bind(hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("CAS metadata query failed: {e}")))?;

        Ok(row.map(|r| {
            let state_str: String = r.get("state");
            let state = match state_str.as_str() {
                "REQUESTED" => ContentLifecycleState::Requested,
                "DOWNLOADING" => ContentLifecycleState::Downloading,
                "TEMPORARY" => ContentLifecycleState::Temporary,
                "VALIDATING" => ContentLifecycleState::Validating,
                "COMMITTED" => ContentLifecycleState::Committed,
                "AVAILABLE" => ContentLifecycleState::Available,
                "EXPIRED" => ContentLifecycleState::Expired,
                "EVICTED" => ContentLifecycleState::Evicted,
                "FAILED" => ContentLifecycleState::Failed,
                "CANCELLED" => ContentLifecycleState::Cancelled,
                _ => ContentLifecycleState::Corrupted,
            };
            ContentObjectRecord {
                hash: r.get("hash"),
                storage_path: r.get("storage_path"),
                content_type: r.get("content_type"),
                size: r.get::<i64, _>("size").max(0) as u64,
                state,
                ref_count: r.get::<i64, _>("ref_count").max(0) as u64,
                created_at: r.get("created_at"),
                last_accessed_at: r.get("last_accessed_at"),
            }
        }))
    }
}
