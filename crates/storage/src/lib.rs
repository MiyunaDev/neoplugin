//! SQLite-backed plugin metadata store and layered ADR-010 storage architecture.

pub mod content_cache;
pub mod http_cache;
pub mod kv;
pub mod namespace;
pub mod platform;
pub mod quota;
pub mod temp;

pub use content_cache::{ContentCacheStore, ContentLifecycleState, ContentObjectRecord};
pub use http_cache::{
    CacheControlDirectives, CachedHttpResponse, HttpCacheLookup, HttpCacheRequest,
    HttpCacheResponse, HttpCacheStore,
};
pub use kv::{ExtensionStorage, KvStore, MigrationContext, StorageMigration};
pub use namespace::{NamespaceIdentity, NamespaceManager, StorageDomain};
pub use platform::{DefaultPlatformStorageAdapter, PlatformStorageAdapter};
pub use quota::{
    QuotaDomain, QuotaManager, QuotaStatus, DEFAULT_QUOTA_CONTENT_CACHE,
    DEFAULT_QUOTA_EXTENSION_CACHE, DEFAULT_QUOTA_EXTENSION_KV, DEFAULT_QUOTA_HTTP_CACHE,
    DEFAULT_QUOTA_PACKAGE_CACHE, DEFAULT_QUOTA_RUNTIME_TEMP,
};
pub use temp::TempStorageManager;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use uee_core::{PluginState, UeeError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRecord {
    pub id: String,
    pub version: String,
    pub state: PluginState,
    pub install_dir: String,
    pub manifest_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    pub bytes_used: u64,
    pub quota_bytes: u64,
    pub remaining_bytes: u64,
    pub key_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogRecord {
    pub id: String,
    pub timestamp: String,
    pub plugin_id: String,
    pub source_instance_id: Option<String>,
    pub event_type: String,
    pub result: String,
    pub details_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionVersionRecord {
    pub plugin_id: String,
    pub version: String,
    pub package_path: String,
    pub installed_at: i64,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryRecord {
    pub id: String,
    pub config_json: String,
    pub last_synced_at: Option<i64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Clone)]
pub struct UeeStorage {
    pool: SqlitePool,
    data_root: PathBuf,
}

impl UeeStorage {
    pub async fn connect(db_path: &Path, data_root: &Path) -> Result<Self, UeeError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| UeeError::Internal(format!("Failed creating DB parent dir: {e}")))?;
        }
        std::fs::create_dir_all(data_root)
            .map_err(|e| UeeError::Internal(format!("Failed creating data root dir: {e}")))?;

        let db_url = format!("sqlite://{}?mode=rwc", db_path.to_string_lossy());
        let opts = SqliteConnectOptions::from_str(&db_url)
            .map_err(|e| UeeError::Internal(format!("Invalid SQLite URL: {e}")))?
            .create_if_missing(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(opts)
            .await
            .map_err(|e| UeeError::Internal(format!("SQLite connect failed: {e}")))?;

        let storage = Self {
            pool,
            data_root: data_root.to_path_buf(),
        };
        storage.migrate().await?;
        Ok(storage)
    }

    async fn migrate(&self) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS plugins (
                id TEXT PRIMARY KEY,
                version TEXT NOT NULL,
                state TEXT NOT NULL,
                install_dir TEXT NOT NULL,
                manifest_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            CREATE TABLE IF NOT EXISTS plugin_kv (
                plugin_id TEXT NOT NULL,
                key TEXT NOT NULL,
                value_json TEXT NOT NULL,
                byte_len INTEGER NOT NULL,
                PRIMARY KEY (plugin_id, key)
            );
            CREATE TABLE IF NOT EXISTS security_audit_logs (
                id TEXT PRIMARY KEY,
                timestamp TEXT NOT NULL,
                plugin_id TEXT NOT NULL,
                source_instance_id TEXT,
                event_type TEXT NOT NULL,
                result TEXT NOT NULL,
                details_json TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_security_audit_logs_plugin
                ON security_audit_logs (plugin_id, timestamp);
            CREATE TABLE IF NOT EXISTS extension_versions (
                plugin_id TEXT NOT NULL,
                version TEXT NOT NULL,
                package_path TEXT NOT NULL,
                installed_at INTEGER NOT NULL DEFAULT (unixepoch()),
                is_active INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (plugin_id, version)
            );
            CREATE TABLE IF NOT EXISTS repositories (
                id TEXT PRIMARY KEY,
                config_json TEXT NOT NULL,
                last_synced_at INTEGER,
                etag TEXT,
                last_modified TEXT
            );

            -- ADR-010: Persistent Extension Storage
            CREATE TABLE IF NOT EXISTS extension_storage (
                id TEXT PRIMARY KEY,
                extension_id TEXT NOT NULL,
                source_instance_id TEXT NOT NULL,
                account_id TEXT,
                key TEXT NOT NULL,
                value BLOB NOT NULL,
                schema_version INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_extension_storage_ns_key
                ON extension_storage (extension_id, source_instance_id, COALESCE(account_id, ''), key);

            -- ADR-010: HTTP Cache Entries
            CREATE TABLE IF NOT EXISTS cache_entries (
                id TEXT PRIMARY KEY,
                namespace TEXT NOT NULL,
                cache_key TEXT NOT NULL,
                method TEXT NOT NULL DEFAULT 'GET',
                normalized_url TEXT NOT NULL DEFAULT '',
                status_code INTEGER NOT NULL DEFAULT 200,
                response_headers_json TEXT NOT NULL DEFAULT '{}',
                etag TEXT,
                last_modified TEXT,
                cache_control TEXT,
                vary_headers_json TEXT,
                auth_context_digest TEXT NOT NULL DEFAULT 'anonymous',
                tags_json TEXT NOT NULL DEFAULT '[]',
                content_hash TEXT,
                content_length INTEGER NOT NULL DEFAULT 0,
                expires_at INTEGER,
                stale_while_revalidate_until INTEGER,
                last_accessed_at INTEGER NOT NULL DEFAULT (unixepoch()),
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                UNIQUE(namespace, cache_key)
            );
            CREATE INDEX IF NOT EXISTS idx_cache_entries_auth
                ON cache_entries (auth_context_digest);

            -- ADR-010: Content-Addressable Storage Objects & Namespace References
            CREATE TABLE IF NOT EXISTS content_objects (
                hash TEXT PRIMARY KEY,
                storage_path TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size INTEGER NOT NULL,
                state TEXT NOT NULL DEFAULT 'AVAILABLE',
                ref_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                last_accessed_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            CREATE TABLE IF NOT EXISTS content_references (
                namespace TEXT NOT NULL,
                hash TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY (namespace, hash)
            );

            -- ADR-010: Storage Quotas
            CREATE TABLE IF NOT EXISTS storage_quotas (
                namespace TEXT NOT NULL,
                storage_type TEXT NOT NULL,
                quota_bytes INTEGER NOT NULL,
                used_bytes INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY (namespace, storage_type)
            );

            -- ADR-009: Authentication & Sessions
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                source_instance_id TEXT NOT NULL,
                label TEXT NOT NULL,
                authentication_method TEXT NOT NULL,
                state TEXT NOT NULL,
                created_at TEXT NOT NULL,
                last_authenticated_at TEXT
            );
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                extension_id TEXT NOT NULL DEFAULT '',
                account_id TEXT,
                source_instance_id TEXT NOT NULL,
                credential_reference TEXT,
                state TEXT NOT NULL,
                expires_at TEXT,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS credential_references (
                id TEXT PRIMARY KEY,
                owner_type TEXT NOT NULL,
                owner_id TEXT NOT NULL,
                backend TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            -- ADR-018: Persistent Event Journal & Acknowledgements
            CREATE TABLE IF NOT EXISTS event_journal (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT UNIQUE NOT NULL,
                event_type TEXT NOT NULL,
                event_version INTEGER NOT NULL,
                payload TEXT NOT NULL,
                created_at TEXT NOT NULL,
                expires_at TEXT
            );
            CREATE TABLE IF NOT EXISTS event_acknowledgements (
                subscriber_id TEXT NOT NULL,
                event_id TEXT NOT NULL,
                acknowledged_at TEXT NOT NULL,
                PRIMARY KEY (subscriber_id, event_id)
            );

            -- ADR-019: Hierarchical Configurations
            CREATE TABLE IF NOT EXISTS configurations (
                config_id TEXT PRIMARY KEY,
                scope_type TEXT NOT NULL,
                scope_id TEXT NOT NULL,
                namespace TEXT NOT NULL,
                schema_version INTEGER NOT NULL,
                config_data TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(scope_type, scope_id, namespace)
            );
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("SQLite migration failed: {e}")))?;

        Ok(())
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    pub fn namespaces(&self) -> NamespaceManager {
        NamespaceManager::new(&self.data_root)
    }

    pub fn quotas(&self) -> QuotaManager {
        QuotaManager::new(self.pool.clone())
    }

    pub fn kv_store(&self) -> KvStore {
        KvStore::new(self.pool.clone(), self.quotas())
    }

    pub fn http_cache(&self) -> HttpCacheStore {
        HttpCacheStore::new(
            self.pool.clone(),
            self.namespaces().http_cache_dir(),
            self.quotas(),
        )
    }

    pub fn content_cache(&self) -> ContentCacheStore {
        ContentCacheStore::new(
            self.pool.clone(),
            self.namespaces().content_cache_dir(),
            self.quotas(),
        )
    }

    pub fn temp_storage(&self) -> TempStorageManager {
        TempStorageManager::new(self.namespaces(), self.quotas())
    }

    pub fn plugin_blob_dir(&self, plugin_id: &str) -> PathBuf {
        self.data_root.join("blobs").join(plugin_id)
    }

    pub fn plugin_cookie_path(&self, plugin_id: &str) -> PathBuf {
        self.data_root.join("cookies").join(format!("{plugin_id}.json"))
    }

    pub async fn upsert_plugin(&self, record: &PluginRecord) -> Result<(), UeeError> {
        let state_str = serde_json::to_string(&record.state)
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        sqlx::query(
            r#"
            INSERT INTO plugins (id, version, state, install_dir, manifest_json)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                version = excluded.version,
                state = excluded.state,
                install_dir = excluded.install_dir,
                manifest_json = excluded.manifest_json,
                updated_at = unixepoch()
            "#,
        )
        .bind(&record.id)
        .bind(&record.version)
        .bind(state_str.trim_matches('"'))
        .bind(&record.install_dir)
        .bind(&record.manifest_json)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed saving plugin record: {e}")))?;
        Ok(())
    }

    pub async fn get_plugin(&self, plugin_id: &str) -> Result<Option<PluginRecord>, UeeError> {
        let row = sqlx::query(
            "SELECT id, version, state, install_dir, manifest_json FROM plugins WHERE id = ?1",
        )
        .bind(plugin_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed querying plugin: {e}")))?;

        match row {
            Some(r) => {
                let state_raw: String = r.get("state");
                let state: PluginState = serde_json::from_str(&format!("\"{state_raw}\""))
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                Ok(Some(PluginRecord {
                    id: r.get("id"),
                    version: r.get("version"),
                    state,
                    install_dir: r.get("install_dir"),
                    manifest_json: r.get("manifest_json"),
                }))
            }
            None => Ok(None),
        }
    }

    pub async fn list_plugins(&self) -> Result<Vec<PluginRecord>, UeeError> {
        let rows = sqlx::query(
            "SELECT id, version, state, install_dir, manifest_json FROM plugins ORDER BY id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed listing plugins: {e}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let state_raw: String = r.get("state");
            let state: PluginState = serde_json::from_str(&format!("\"{state_raw}\""))
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            out.push(PluginRecord {
                id: r.get("id"),
                version: r.get("version"),
                state,
                install_dir: r.get("install_dir"),
                manifest_json: r.get("manifest_json"),
            });
        }
        Ok(out)
    }

    pub async fn remove_plugin(&self, plugin_id: &str) -> Result<(), UeeError> {
        sqlx::query("DELETE FROM plugin_kv WHERE plugin_id = ?1")
            .bind(plugin_id)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        sqlx::query("DELETE FROM plugins WHERE id = ?1")
            .bind(plugin_id)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        Ok(())
    }

    pub async fn kv_get(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> Result<Option<serde_json::Value>, UeeError> {
        let row = sqlx::query(
            "SELECT value_json FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2",
        )
        .bind(plugin_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        match row {
            Some(r) => {
                let raw: String = r.get("value_json");
                let val = serde_json::from_str(&raw)
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                Ok(Some(val))
            }
            None => Ok(None),
        }
    }

    pub async fn kv_set(
        &self,
        plugin_id: &str,
        key: &str,
        value: &serde_json::Value,
        quota_bytes: u64,
    ) -> Result<(), UeeError> {
        let value_json = serde_json::to_string(value)
            .map_err(|e| UeeError::Validation(e.to_string()))?;
        let new_len = (key.len() + value_json.len()) as i64;

        let usage = self.kv_usage(plugin_id, quota_bytes).await?;
        let existing_len: i64 = sqlx::query_scalar(
            "SELECT COALESCE(byte_len, 0) FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2",
        )
        .bind(plugin_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?
        .unwrap_or(0);

        let projected = usage.bytes_used.saturating_sub(existing_len as u64) + new_len as u64;
        if projected > quota_bytes {
            return Err(UeeError::QuotaExceeded(format!(
                "Storage quota exceeded for '{plugin_id}': {projected} > {quota_bytes} bytes"
            )));
        }

        sqlx::query(
            r#"
            INSERT INTO plugin_kv (plugin_id, key, value_json, byte_len)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(plugin_id, key) DO UPDATE SET
                value_json = excluded.value_json,
                byte_len = excluded.byte_len
            "#,
        )
        .bind(plugin_id)
        .bind(key)
        .bind(value_json)
        .bind(new_len)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        Ok(())
    }

    pub async fn kv_remove(&self, plugin_id: &str, key: &str) -> Result<(), UeeError> {
        sqlx::query("DELETE FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2")
            .bind(plugin_id)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        Ok(())
    }

    pub async fn kv_usage(&self, plugin_id: &str, quota_bytes: u64) -> Result<StorageUsage, UeeError> {
        let row = sqlx::query(
            "SELECT COALESCE(SUM(byte_len), 0) AS total_bytes, COUNT(*) AS key_count FROM plugin_kv WHERE plugin_id = ?1",
        )
        .bind(plugin_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        let bytes_used: i64 = row.get("total_bytes");
        let key_count: i64 = row.get("key_count");
        let used = bytes_used.max(0) as u64;

        Ok(StorageUsage {
            bytes_used: used,
            quota_bytes,
            remaining_bytes: quota_bytes.saturating_sub(used),
            key_count: key_count.max(0) as u64,
        })
    }

    /// Appends a security audit log entry (ADR-007 Section 14).
    pub async fn append_audit_log(&self, record: &AuditLogRecord) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            INSERT INTO security_audit_logs
                (id, timestamp, plugin_id, source_instance_id, event_type, result, details_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )
        .bind(&record.id)
        .bind(&record.timestamp)
        .bind(&record.plugin_id)
        .bind(&record.source_instance_id)
        .bind(&record.event_type)
        .bind(&record.result)
        .bind(&record.details_json)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed appending security audit log: {e}")))?;
        Ok(())
    }

    /// Queries security audit logs for a given `plugin_id`, ordered most-recent first.
    pub async fn query_audit_logs(
        &self,
        plugin_id: &str,
        limit: usize,
    ) -> Result<Vec<AuditLogRecord>, UeeError> {
        let rows = sqlx::query(
            r#"
            SELECT id, timestamp, plugin_id, source_instance_id, event_type, result, details_json
            FROM security_audit_logs
            WHERE plugin_id = ?1
            ORDER BY timestamp DESC, id DESC
            LIMIT ?2
            "#,
        )
        .bind(plugin_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed querying security audit logs: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| AuditLogRecord {
                id: r.get("id"),
                timestamp: r.get("timestamp"),
                plugin_id: r.get("plugin_id"),
                source_instance_id: r.get("source_instance_id"),
                event_type: r.get("event_type"),
                result: r.get("result"),
                details_json: r.get("details_json"),
            })
            .collect())
    }

    /// Records an installed extension version for ADR-008 version history and rollback.
    pub async fn record_extension_version(
        &self,
        plugin_id: &str,
        version: &str,
        package_path: &str,
        set_active: bool,
    ) -> Result<(), UeeError> {
        if set_active {
            sqlx::query("UPDATE extension_versions SET is_active = 0 WHERE plugin_id = ?1")
                .bind(plugin_id)
                .execute(&self.pool)
                .await
                .map_err(|e| UeeError::Internal(e.to_string()))?;
        }

        sqlx::query(
            r#"
            INSERT INTO extension_versions (plugin_id, version, package_path, is_active)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(plugin_id, version) DO UPDATE SET
                package_path = excluded.package_path,
                installed_at = unixepoch(),
                is_active = excluded.is_active
            "#,
        )
        .bind(plugin_id)
        .bind(version)
        .bind(package_path)
        .bind(if set_active { 1i64 } else { 0i64 })
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed recording extension version: {e}")))?;
        Ok(())
    }

    /// Lists all recorded versions for `plugin_id`.
    pub async fn list_extension_versions(
        &self,
        plugin_id: &str,
    ) -> Result<Vec<ExtensionVersionRecord>, UeeError> {
        let rows = sqlx::query(
            r#"
            SELECT plugin_id, version, package_path, installed_at, is_active
            FROM extension_versions
            WHERE plugin_id = ?1
            ORDER BY installed_at DESC, version DESC
            "#,
        )
        .bind(plugin_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed listing extension versions: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| ExtensionVersionRecord {
                plugin_id: r.get("plugin_id"),
                version: r.get("version"),
                package_path: r.get("package_path"),
                installed_at: r.get("installed_at"),
                is_active: r.get::<i64, _>("is_active") != 0,
            })
            .collect())
    }

    /// Switches the active version for `plugin_id` (used for rollback).
    pub async fn set_active_extension_version(
        &self,
        plugin_id: &str,
        version: &str,
    ) -> Result<(), UeeError> {
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM extension_versions WHERE plugin_id = ?1 AND version = ?2",
        )
        .bind(plugin_id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        if exists.is_none() {
            return Err(UeeError::NotFound(format!(
                "Extension '{plugin_id}' version '{version}' not found"
            )));
        }

        sqlx::query("UPDATE extension_versions SET is_active = 0 WHERE plugin_id = ?1")
            .bind(plugin_id)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        sqlx::query(
            "UPDATE extension_versions SET is_active = 1 WHERE plugin_id = ?1 AND version = ?2",
        )
        .bind(plugin_id)
        .bind(version)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(e.to_string()))?;

        Ok(())
    }

    /// Upserts a repository configuration record.
    pub async fn upsert_repository(&self, record: &RepositoryRecord) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            INSERT INTO repositories (id, config_json, last_synced_at, etag, last_modified)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                config_json = excluded.config_json,
                last_synced_at = excluded.last_synced_at,
                etag = excluded.etag,
                last_modified = excluded.last_modified
            "#,
        )
        .bind(&record.id)
        .bind(&record.config_json)
        .bind(record.last_synced_at)
        .bind(&record.etag)
        .bind(&record.last_modified)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed saving repository record: {e}")))?;
        Ok(())
    }

    /// Lists all configured repository records.
    pub async fn list_repositories(&self) -> Result<Vec<RepositoryRecord>, UeeError> {
        let rows = sqlx::query(
            "SELECT id, config_json, last_synced_at, etag, last_modified FROM repositories ORDER BY id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Failed listing repositories: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| RepositoryRecord {
                id: r.get("id"),
                config_json: r.get("config_json"),
                last_synced_at: r.get("last_synced_at"),
                etag: r.get("etag"),
                last_modified: r.get("last_modified"),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn isolates_kv_namespaces_and_enforces_quota() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("uee.db");
        let storage = UeeStorage::connect(&db_path, dir.path()).await.unwrap();

        storage
            .kv_set("org.a", "token", &serde_json::json!("alpha"), 1024)
            .await
            .unwrap();
        storage
            .kv_set("org.b", "token", &serde_json::json!("beta"), 1024)
            .await
            .unwrap();

        assert_eq!(
            storage.kv_get("org.a", "token").await.unwrap(),
            Some(serde_json::json!("alpha"))
        );
        assert_eq!(
            storage.kv_get("org.b", "token").await.unwrap(),
            Some(serde_json::json!("beta"))
        );

        let err = storage
            .kv_set("org.a", "big", &serde_json::json!("x".repeat(2000)), 1024)
            .await
            .unwrap_err();
        assert!(matches!(err, UeeError::QuotaExceeded(_)));
    }

    #[tokio::test]
    async fn stores_and_queries_audit_logs_and_extension_versions() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("uee.db");
        let storage = UeeStorage::connect(&db_path, dir.path()).await.unwrap();

        storage
            .append_audit_log(&AuditLogRecord {
                id: "evt-1".into(),
                timestamp: "1000".into(),
                plugin_id: "org.miyunadev.demo".into(),
                source_instance_id: Some("src-1".into()),
                event_type: "permission_granted".into(),
                result: "success".into(),
                details_json: Some(r#"{"capability":"network.http"}"#.into()),
            })
            .await
            .unwrap();

        let logs = storage
            .query_audit_logs("org.miyunadev.demo", 10)
            .await
            .unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].event_type, "permission_granted");

        storage
            .record_extension_version("org.miyunadev.demo", "1.0.0", "/ext/1.0.0", true)
            .await
            .unwrap();
        storage
            .record_extension_version("org.miyunadev.demo", "1.1.0", "/ext/1.1.0", true)
            .await
            .unwrap();

        let versions = storage
            .list_extension_versions("org.miyunadev.demo")
            .await
            .unwrap();
        assert_eq!(versions.len(), 2);
        assert!(versions
            .iter()
            .any(|v| v.version == "1.1.0" && v.is_active));
        assert!(versions
            .iter()
            .any(|v| v.version == "1.0.0" && !v.is_active));

        // Rollback to 1.0.0
        storage
            .set_active_extension_version("org.miyunadev.demo", "1.0.0")
            .await
            .unwrap();
        let versions = storage
            .list_extension_versions("org.miyunadev.demo")
            .await
            .unwrap();
        assert!(versions
            .iter()
            .any(|v| v.version == "1.0.0" && v.is_active));
        assert!(versions
            .iter()
            .any(|v| v.version == "1.1.0" && !v.is_active));

        // Repository persistence
        storage
            .upsert_repository(&RepositoryRecord {
                id: "repo-official".into(),
                config_json: r#"{"url":"https://example.org/repo"}"#.into(),
                last_synced_at: Some(12345),
                etag: Some("\"abc\"".into()),
                last_modified: None,
            })
            .await
            .unwrap();
        let repos = storage.list_repositories().await.unwrap();
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].id, "repo-official");
    }

    #[tokio::test]
    async fn creates_all_adr_tables_and_enforces_namespace_isolation() {
        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();

        for table in [
            "extension_storage",
            "cache_entries",
            "content_objects",
            "storage_quotas",
            "accounts",
            "sessions",
            "credential_references",
            "event_journal",
            "event_acknowledgements",
            "configurations",
        ] {
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
            )
            .bind(table)
            .fetch_optional(storage.pool())
            .await
            .unwrap();
            assert_eq!(exists.as_deref(), Some(table), "missing table {table}");
        }

        let ns_mgr = storage.namespaces();
        let ns = NamespaceIdentity::new("com.example.ext", "src-1", Some("acc-1".into())).unwrap();
        let p = ns_mgr.extension_dir(&ns, StorageDomain::Storage).unwrap();
        assert!(p.ends_with(
            PathBuf::from("uee")
                .join("extensions")
                .join("com.example.ext")
                .join("storage")
                .join("src-1")
                .join("acc-1")
        ));

        // Path traversal rejected
        assert!(NamespaceIdentity::new("../evil", "src-1", None).is_err());
        assert!(ns_mgr
            .resolve_extension_path(&ns, StorageDomain::Temp, "../../secret.txt")
            .is_err());
        assert!(ns_mgr
            .resolve_extension_path(&ns, StorageDomain::Temp, "sub\\file.txt")
            .is_err());
    }

    #[tokio::test]
    async fn quota_manager_defaults_and_enforcement() {
        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let quotas = storage.quotas();

        assert_eq!(QuotaDomain::ExtensionKv.default_quota_bytes(), 10 * 1024 * 1024);
        assert_eq!(QuotaDomain::ExtensionCache.default_quota_bytes(), 100 * 1024 * 1024);
        assert_eq!(QuotaDomain::RuntimeTemp.default_quota_bytes(), 50 * 1024 * 1024);
        assert_eq!(QuotaDomain::HttpCache.default_quota_bytes(), 200 * 1024 * 1024);
        assert_eq!(QuotaDomain::ContentCache.default_quota_bytes(), 1024 * 1024 * 1024);
        assert_eq!(QuotaDomain::PackageCache.default_quota_bytes(), 500 * 1024 * 1024);

        quotas
            .set_quota("ext-a/src-1", QuotaDomain::ExtensionKv, 64)
            .await
            .unwrap();
        quotas
            .check_and_reserve("ext-a/src-1", QuotaDomain::ExtensionKv, 40)
            .await
            .unwrap();
        let err = quotas
            .check_and_reserve("ext-a/src-1", QuotaDomain::ExtensionKv, 30)
            .await
            .unwrap_err();
        assert!(matches!(err, UeeError::QuotaExceeded(ref msg) if msg.contains("STORAGE_QUOTA_EXCEEDED")));
    }

    #[tokio::test]
    async fn kv_store_crud_batch_and_migrations() {
        struct V1ToV2;
        #[async_trait::async_trait]
        impl StorageMigration for V1ToV2 {
            fn from_version(&self) -> i64 {
                1
            }
            fn to_version(&self) -> i64 {
                2
            }
            async fn migrate(&self, ctx: &MigrationContext<'_>) -> Result<(), UeeError> {
                if let Some(old) = ctx.store.get::<String>(ctx.namespace, "old_key").await? {
                    ctx.store
                        .set(ctx.namespace, "new_key", &format!("migrated:{old}"))
                        .await?;
                    ctx.store.remove(ctx.namespace, "old_key").await?;
                }
                Ok(())
            }
        }

        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let kv = storage.kv_store();
        let ns1 = NamespaceIdentity::new("ext.kv", "inst-1", None).unwrap();
        let ns2 = NamespaceIdentity::new("ext.kv", "inst-1", Some("user-2".into())).unwrap();

        kv.set(&ns1, "old_key", &"v1".to_string()).await.unwrap();
        kv.set(&ns2, "old_key", &"other".to_string()).await.unwrap();
        assert!(kv.has(&ns1, "old_key").await.unwrap());

        kv.set_many(&ns1, &[("a", 1i32), ("b", 2i32)])
            .await
            .unwrap();
        let many: std::collections::HashMap<String, Option<i32>> =
            kv.get_many(&ns1, &["a", "b", "missing"]).await.unwrap();
        assert_eq!(many.get("a").copied().flatten(), Some(1));
        assert_eq!(many.get("b").copied().flatten(), Some(2));
        assert_eq!(many.get("missing").copied().flatten(), None);

        let keys = kv.keys(&ns1).await.unwrap();
        assert_eq!(keys, vec!["a", "b", "old_key"]);

        let new_ver = kv.run_migrations(&ns1, &[Box::new(V1ToV2)]).await.unwrap();
        assert_eq!(new_ver, 2);
        assert_eq!(
            kv.get::<String>(&ns1, "new_key").await.unwrap(),
            Some("migrated:v1".to_string())
        );
        assert!(!kv.has(&ns1, "old_key").await.unwrap());
        // ns2 untouched
        assert_eq!(
            kv.get::<String>(&ns2, "old_key").await.unwrap(),
            Some("other".to_string())
        );

        kv.remove_many(&ns1, &["a", "b"]).await.unwrap();
        assert_eq!(kv.keys(&ns1).await.unwrap(), vec!["new_key"]);
        kv.clear(&ns1).await.unwrap();
        assert!(kv.keys(&ns1).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn http_cache_semantics_auth_isolation_and_invalidation() {
        use std::collections::BTreeMap;

        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let http = storage.http_cache();

        let mut req_headers = BTreeMap::new();
        req_headers.insert("Accept-Language".into(), "en-US".into());
        let req_a = HttpCacheRequest {
            method: "GET".into(),
            url: "https://api.example.com/feed".into(),
            headers: req_headers.clone(),
            auth_context: Some("secret-session-token-A".into()),
        };

        let mut resp_headers = BTreeMap::new();
        resp_headers.insert(
            "Cache-Control".into(),
            "private, max-age=60, stale-while-revalidate=30".into(),
        );
        resp_headers.insert("ETag".into(), "\"v1\"".into());
        resp_headers.insert("Vary".into(), "Accept-Language".into());

        http.store_at(
            "ext.one/src-1",
            &req_a,
            &HttpCacheResponse {
                status_code: 200,
                headers: resp_headers,
                body: b"feed-A".to_vec(),
            },
            &["feed"],
            1000,
        )
        .await
        .unwrap();

        // Auth digest never stores plaintext token
        let stored_digest: String = sqlx::query_scalar("SELECT auth_context_digest FROM cache_entries LIMIT 1")
            .fetch_one(storage.pool())
            .await
            .unwrap();
        assert!(!stored_digest.contains("secret-session-token-A"));

        // Fresh at t=1030
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_a, 1030).await.unwrap(),
            HttpCacheLookup::Fresh(r) if r.body == b"feed-A"
        ));

        // Vary mismatch misses
        let mut req_fr = req_a.clone();
        req_fr.headers.insert("Accept-Language".into(), "fr-FR".into());
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_fr, 1030).await.unwrap(),
            HttpCacheLookup::Miss
        ));

        // Different auth context misses
        let mut req_b = req_a.clone();
        req_b.auth_context = Some("secret-session-token-B".into());
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_b, 1030).await.unwrap(),
            HttpCacheLookup::Miss
        ));

        // Stale-while-revalidate at t=1070
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_a, 1070).await.unwrap(),
            HttpCacheLookup::StaleWhileRevalidate(_)
        ));

        // Expired past SWR at t=1100 -> Revalidate with ETag
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_a, 1100).await.unwrap(),
            HttpCacheLookup::Revalidate { etag: Some(e), .. } if e == "\"v1\""
        ));

        // Invalidate by session
        let removed = http.invalidate_by_session("secret-session-token-A").await.unwrap();
        assert_eq!(removed, 1);
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_a, 1030).await.unwrap(),
            HttpCacheLookup::Miss
        ));

        // no-store is never cached
        let mut no_store_hdrs = BTreeMap::new();
        no_store_hdrs.insert("Cache-Control".into(), "no-store".into());
        http.store_at(
            "ext.one/src-1",
            &req_a,
            &HttpCacheResponse {
                status_code: 200,
                headers: no_store_hdrs,
                body: b"sensitive".to_vec(),
            },
            &[],
            1000,
        )
        .await
        .unwrap();
        assert!(matches!(
            http.lookup_at("ext.one/src-1", &req_a, 1001).await.unwrap(),
            HttpCacheLookup::Miss
        ));
    }

    #[tokio::test]
    async fn content_cache_cas_dedup_refcount_and_isolation() {
        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let cas = storage.content_cache();

        let payload = b"hello-cas-image-bytes";
        let rec1 = cas.put("ext.a/src-1", "image/png", payload).await.unwrap();
        assert_eq!(rec1.ref_count, 1);
        assert_eq!(rec1.state, ContentLifecycleState::Available);
        assert!(rec1.storage_path.contains("sha256"));

        // Second namespace puts identical bytes -> deduplicated, ref_count == 2
        let rec2 = cas.put("ext.b/src-1", "image/png", payload).await.unwrap();
        assert_eq!(rec2.hash, rec1.hash);
        assert_eq!(rec2.ref_count, 2);

        // Third namespace without reference cannot read it
        assert!(cas.get("ext.c/src-1", &rec1.hash).await.unwrap().is_none());

        // Release from ext.a keeps blob for ext.b
        assert!(!cas.release("ext.a/src-1", &rec1.hash).await.unwrap());
        assert!(cas.get("ext.b/src-1", &rec1.hash).await.unwrap().is_some());

        // Release from ext.b deletes physical blob
        assert!(cas.release("ext.b/src-1", &rec1.hash).await.unwrap());
        assert!(!std::path::Path::new(&rec1.storage_path).exists());
    }

    #[tokio::test]
    async fn temp_storage_and_platform_adapter() {
        let dir = tempdir().unwrap();
        let adapter = DefaultPlatformStorageAdapter::with_base_dir(dir.path());
        assert!(adapter.database_path().ends_with("uee.db"));

        let storage = UeeStorage::connect(&adapter.database_path(), &adapter.data_dir())
            .await
            .unwrap();
        let temp = storage.temp_storage();
        let ns = NamespaceIdentity::new("ext.temp", "src-1", None).unwrap();

        temp.write_temp(&ns, "scratch/part1.bin", b"12345")
            .await
            .unwrap();
        assert_eq!(
            temp.read_temp(&ns, "scratch/part1.bin").await.unwrap(),
            b"12345"
        );
        temp.cleanup_namespace(&ns).await.unwrap();
        assert!(temp.read_temp(&ns, "scratch/part1.bin").await.is_err());
    }
}
