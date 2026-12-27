//! Quota enforcement and usage tracking per namespace and storage domain (ADR-010 Section 10.4).

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uee_core::UeeError;

/// Default quota: 10 MiB for extension persistent KV storage.
pub const DEFAULT_QUOTA_EXTENSION_KV: u64 = 10 * 1024 * 1024;
/// Default quota: 100 MiB for extension cache.
pub const DEFAULT_QUOTA_EXTENSION_CACHE: u64 = 100 * 1024 * 1024;
/// Default quota: 50 MiB for runtime temporary storage.
pub const DEFAULT_QUOTA_RUNTIME_TEMP: u64 = 50 * 1024 * 1024;
/// Default quota: 200 MiB for HTTP cache.
pub const DEFAULT_QUOTA_HTTP_CACHE: u64 = 200 * 1024 * 1024;
/// Default quota: 1 GiB for content cache.
pub const DEFAULT_QUOTA_CONTENT_CACHE: u64 = 1024 * 1024 * 1024;
/// Default quota: 500 MiB for package cache.
pub const DEFAULT_QUOTA_PACKAGE_CACHE: u64 = 500 * 1024 * 1024;

/// Storage domains subject to quota enforcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaDomain {
    ExtensionKv,
    ExtensionCache,
    RuntimeTemp,
    HttpCache,
    ContentCache,
    PackageCache,
}

impl QuotaDomain {
    pub fn as_str(self) -> &'static str {
        match self {
            QuotaDomain::ExtensionKv => "extension_kv",
            QuotaDomain::ExtensionCache => "extension_cache",
            QuotaDomain::RuntimeTemp => "runtime_temp",
            QuotaDomain::HttpCache => "http_cache",
            QuotaDomain::ContentCache => "content_cache",
            QuotaDomain::PackageCache => "package_cache",
        }
    }

    pub fn default_quota_bytes(self) -> u64 {
        match self {
            QuotaDomain::ExtensionKv => DEFAULT_QUOTA_EXTENSION_KV,
            QuotaDomain::ExtensionCache => DEFAULT_QUOTA_EXTENSION_CACHE,
            QuotaDomain::RuntimeTemp => DEFAULT_QUOTA_RUNTIME_TEMP,
            QuotaDomain::HttpCache => DEFAULT_QUOTA_HTTP_CACHE,
            QuotaDomain::ContentCache => DEFAULT_QUOTA_CONTENT_CACHE,
            QuotaDomain::PackageCache => DEFAULT_QUOTA_PACKAGE_CACHE,
        }
    }
}

/// Snapshot of quota and current usage for a `(namespace, domain)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaStatus {
    pub namespace: String,
    pub storage_type: QuotaDomain,
    pub quota_bytes: u64,
    pub used_bytes: u64,
    pub remaining_bytes: u64,
}

/// Manages per-namespace and per-domain storage quotas backed by `storage_quotas`.
#[derive(Clone)]
pub struct QuotaManager {
    pool: SqlitePool,
}

impl QuotaManager {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Configures an explicit quota limit (in bytes) for `(namespace, domain)`.
    pub async fn set_quota(
        &self,
        namespace: &str,
        domain: QuotaDomain,
        quota_bytes: u64,
    ) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            INSERT INTO storage_quotas (namespace, storage_type, quota_bytes, used_bytes, updated_at)
            VALUES (?1, ?2, ?3, 0, unixepoch())
            ON CONFLICT(namespace, storage_type) DO UPDATE SET
                quota_bytes = excluded.quota_bytes,
                updated_at = unixepoch()
            "#,
        )
        .bind(namespace)
        .bind(domain.as_str())
        .bind(quota_bytes as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed setting quota: {e}")))?;
        Ok(())
    }

    /// Retrieves the current quota status, using domain defaults if not explicitly overridden.
    pub async fn get_status(
        &self,
        namespace: &str,
        domain: QuotaDomain,
    ) -> Result<QuotaStatus, UeeError> {
        let row = sqlx::query(
            "SELECT quota_bytes, used_bytes FROM storage_quotas WHERE namespace = ?1 AND storage_type = ?2",
        )
        .bind(namespace)
        .bind(domain.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed querying quota: {e}")))?;

        let (quota_bytes, used_bytes) = match row {
            Some(r) => {
                let q: i64 = r.get("quota_bytes");
                let u: i64 = r.get("used_bytes");
                (q.max(0) as u64, u.max(0) as u64)
            }
            None => (domain.default_quota_bytes(), 0),
        };

        Ok(QuotaStatus {
            namespace: namespace.to_string(),
            storage_type: domain,
            quota_bytes,
            used_bytes,
            remaining_bytes: quota_bytes.saturating_sub(used_bytes),
        })
    }

    /// Checks whether `additional_bytes` fits within the quota and reserves it atomically.
    /// Returns `UeeError::QuotaExceeded` with `STORAGE_QUOTA_EXCEEDED` on overflow.
    pub async fn check_and_reserve(
        &self,
        namespace: &str,
        domain: QuotaDomain,
        additional_bytes: u64,
    ) -> Result<QuotaStatus, UeeError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| UeeError::Internal(format!("Failed starting quota tx: {e}")))?;

        let row = sqlx::query(
            "SELECT quota_bytes, used_bytes FROM storage_quotas WHERE namespace = ?1 AND storage_type = ?2",
        )
        .bind(namespace)
        .bind(domain.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed reading quota in tx: {e}")))?;

        let (quota_bytes, used_bytes) = match row {
            Some(r) => (
                r.get::<i64, _>("quota_bytes").max(0) as u64,
                r.get::<i64, _>("used_bytes").max(0) as u64,
            ),
            None => (domain.default_quota_bytes(), 0),
        };

        let projected = used_bytes.saturating_add(additional_bytes);
        if projected > quota_bytes {
            return Err(UeeError::QuotaExceeded(format!(
                "STORAGE_QUOTA_EXCEEDED: namespace '{namespace}' domain '{}' ({projected} > {quota_bytes} bytes)",
                domain.as_str()
            )));
        }

        sqlx::query(
            r#"
            INSERT INTO storage_quotas (namespace, storage_type, quota_bytes, used_bytes, updated_at)
            VALUES (?1, ?2, ?3, ?4, unixepoch())
            ON CONFLICT(namespace, storage_type) DO UPDATE SET
                used_bytes = excluded.used_bytes,
                updated_at = unixepoch()
            "#,
        )
        .bind(namespace)
        .bind(domain.as_str())
        .bind(quota_bytes as i64)
        .bind(projected as i64)
        .execute(&mut *tx)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed updating quota usage: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| UeeError::Internal(format!("Failed committing quota tx: {e}")))?;

        Ok(QuotaStatus {
            namespace: namespace.to_string(),
            storage_type: domain,
            quota_bytes,
            used_bytes: projected,
            remaining_bytes: quota_bytes.saturating_sub(projected),
        })
    }

    /// Releases `freed_bytes` from the current usage (saturating at 0).
    pub async fn release(
        &self,
        namespace: &str,
        domain: QuotaDomain,
        freed_bytes: u64,
    ) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            UPDATE storage_quotas
            SET used_bytes = MAX(0, used_bytes - ?3), updated_at = unixepoch()
            WHERE namespace = ?1 AND storage_type = ?2
            "#,
        )
        .bind(namespace)
        .bind(domain.as_str())
        .bind(freed_bytes as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed releasing quota: {e}")))?;
        Ok(())
    }

    /// Explicitly sets `used_bytes` (e.g., after recalculation or clear).
    pub async fn set_usage(
        &self,
        namespace: &str,
        domain: QuotaDomain,
        used_bytes: u64,
    ) -> Result<(), UeeError> {
        let default_q = domain.default_quota_bytes();
        sqlx::query(
            r#"
            INSERT INTO storage_quotas (namespace, storage_type, quota_bytes, used_bytes, updated_at)
            VALUES (?1, ?2, ?3, ?4, unixepoch())
            ON CONFLICT(namespace, storage_type) DO UPDATE SET
                used_bytes = excluded.used_bytes,
                updated_at = unixepoch()
            "#,
        )
        .bind(namespace)
        .bind(domain.as_str())
        .bind(default_q as i64)
        .bind(used_bytes as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed setting quota usage: {e}")))?;
        Ok(())
    }
}
