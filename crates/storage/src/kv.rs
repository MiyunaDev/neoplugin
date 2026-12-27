//! Persistent Extension Storage (KV Store) with transactions, quotas, and migrations (ADR-010 Section 7).

use crate::namespace::NamespaceIdentity;
use crate::quota::{QuotaDomain, QuotaManager};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use uee_core::UeeError;
use uuid::Uuid;

/// Alias matching ADR-010's `ExtensionStorage` terminology.
pub type ExtensionStorage = KvStore;

/// Context passed to `StorageMigration::migrate` for a scoped namespace.
pub struct MigrationContext<'a> {
    pub store: &'a KvStore,
    pub namespace: &'a NamespaceIdentity,
}

/// Versioned schema migration for a single extension namespace.
#[async_trait]
pub trait StorageMigration: Send + Sync {
    fn from_version(&self) -> i64;
    fn to_version(&self) -> i64;
    async fn migrate(&self, ctx: &MigrationContext<'_>) -> Result<(), UeeError>;
}

/// Persistent namespaced key-value store backed by `extension_storage`.
#[derive(Clone)]
pub struct KvStore {
    pool: SqlitePool,
    quotas: QuotaManager,
}

impl KvStore {
    pub fn new(pool: SqlitePool, quotas: QuotaManager) -> Self {
        Self { pool, quotas }
    }

    pub async fn get<T: DeserializeOwned>(
        &self,
        ns: &NamespaceIdentity,
        key: &str,
    ) -> Result<Option<T>, UeeError> {
        let row = sqlx::query(
            r#"
            SELECT value FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
              AND key = ?4
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV get failed: {e}")))?;

        match row {
            Some(r) => {
                let raw: Vec<u8> = r.get("value");
                let parsed = serde_json::from_slice(&raw)
                    .map_err(|e| UeeError::Internal(format!("KV deserialize failed: {e}")))?;
                Ok(Some(parsed))
            }
            None => Ok(None),
        }
    }

    pub async fn set<T: Serialize>(
        &self,
        ns: &NamespaceIdentity,
        key: &str,
        value: &T,
    ) -> Result<(), UeeError> {
        self.set_with_version(ns, key, value, 1).await
    }

    pub async fn set_with_version<T: Serialize>(
        &self,
        ns: &NamespaceIdentity,
        key: &str,
        value: &T,
        schema_version: i64,
    ) -> Result<(), UeeError> {
        let bytes = serde_json::to_vec(value)
            .map_err(|e| UeeError::Validation(format!("KV serialize failed: {e}")))?;
        let new_len = (key.len() + bytes.len()) as u64;
        let existing_len = self.entry_byte_len(ns, key).await?;

        if new_len > existing_len {
            self.quotas
                .check_and_reserve(&ns.key(), QuotaDomain::ExtensionKv, new_len - existing_len)
                .await?;
        } else if existing_len > new_len {
            self.quotas
                .release(&ns.key(), QuotaDomain::ExtensionKv, existing_len - new_len)
                .await?;
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            r#"
            INSERT INTO extension_storage
                (id, extension_id, source_instance_id, account_id, key, value, schema_version, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, unixepoch(), unixepoch())
            ON CONFLICT(extension_id, source_instance_id, COALESCE(account_id, ''), key)
            DO UPDATE SET
                value = excluded.value,
                schema_version = excluded.schema_version,
                updated_at = unixepoch()
            "#,
        )
        .bind(&id)
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .bind(key)
        .bind(&bytes)
        .bind(schema_version)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV set failed: {e}")))?;

        Ok(())
    }

    pub async fn remove(&self, ns: &NamespaceIdentity, key: &str) -> Result<(), UeeError> {
        let existing_len = self.entry_byte_len(ns, key).await?;
        sqlx::query(
            r#"
            DELETE FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
              AND key = ?4
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV remove failed: {e}")))?;

        if existing_len > 0 {
            self.quotas
                .release(&ns.key(), QuotaDomain::ExtensionKv, existing_len)
                .await?;
        }
        Ok(())
    }

    pub async fn clear(&self, ns: &NamespaceIdentity) -> Result<(), UeeError> {
        sqlx::query(
            r#"
            DELETE FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV clear failed: {e}")))?;

        self.quotas
            .set_usage(&ns.key(), QuotaDomain::ExtensionKv, 0)
            .await?;
        Ok(())
    }

    pub async fn keys(&self, ns: &NamespaceIdentity) -> Result<Vec<String>, UeeError> {
        let rows = sqlx::query(
            r#"
            SELECT key FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
            ORDER BY key ASC
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV keys failed: {e}")))?;

        Ok(rows.into_iter().map(|r| r.get("key")).collect())
    }

    pub async fn has(&self, ns: &NamespaceIdentity, key: &str) -> Result<bool, UeeError> {
        let exists: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT 1 FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
              AND key = ?4
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV has failed: {e}")))?;

        Ok(exists.is_some())
    }

    pub async fn get_many<T: DeserializeOwned>(
        &self,
        ns: &NamespaceIdentity,
        keys: &[&str],
    ) -> Result<HashMap<String, Option<T>>, UeeError> {
        let mut out = HashMap::with_capacity(keys.len());
        for &k in keys {
            out.insert(k.to_string(), self.get(ns, k).await?);
        }
        Ok(out)
    }

    /// Atomically sets multiple entries in a single transaction, enforcing quota upfront.
    pub async fn set_many<T: Serialize>(
        &self,
        ns: &NamespaceIdentity,
        entries: &[(&str, T)],
    ) -> Result<(), UeeError> {
        let mut serialized = Vec::with_capacity(entries.len());
        let mut net_delta: i64 = 0;

        for (k, v) in entries {
            let bytes = serde_json::to_vec(v)
                .map_err(|e| UeeError::Validation(format!("KV serialize failed: {e}")))?;
            let new_len = (k.len() + bytes.len()) as i64;
            let existing_len = self.entry_byte_len(ns, k).await? as i64;
            net_delta += new_len - existing_len;
            serialized.push((*k, bytes));
        }

        if net_delta > 0 {
            self.quotas
                .check_and_reserve(&ns.key(), QuotaDomain::ExtensionKv, net_delta as u64)
                .await?;
        }

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| UeeError::Internal(format!("KV set_many tx start failed: {e}")))?;

        for (k, bytes) in serialized {
            let id = Uuid::new_v4().to_string();
            sqlx::query(
                r#"
                INSERT INTO extension_storage
                    (id, extension_id, source_instance_id, account_id, key, value, schema_version, created_at, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, unixepoch(), unixepoch())
                ON CONFLICT(extension_id, source_instance_id, COALESCE(account_id, ''), key)
                DO UPDATE SET
                    value = excluded.value,
                    updated_at = unixepoch()
                "#,
            )
            .bind(&id)
            .bind(&ns.extension_id)
            .bind(&ns.source_instance_id)
            .bind(&ns.account_id)
            .bind(k)
            .bind(&bytes)
            .execute(&mut *tx)
            .await
            .map_err(|e| UeeError::Internal(format!("KV set_many insert failed: {e}")))?;
        }

        tx.commit()
            .await
            .map_err(|e| UeeError::Internal(format!("KV set_many commit failed: {e}")))?;

        if net_delta < 0 {
            self.quotas
                .release(&ns.key(), QuotaDomain::ExtensionKv, (-net_delta) as u64)
                .await?;
        }

        Ok(())
    }

    /// Atomically removes multiple keys in a single transaction.
    pub async fn remove_many(&self, ns: &NamespaceIdentity, keys: &[&str]) -> Result<(), UeeError> {
        let mut freed: u64 = 0;
        for &k in keys {
            freed += self.entry_byte_len(ns, k).await?;
        }

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| UeeError::Internal(format!("KV remove_many tx start failed: {e}")))?;

        for &k in keys {
            sqlx::query(
                r#"
                DELETE FROM extension_storage
                WHERE extension_id = ?1
                  AND source_instance_id = ?2
                  AND COALESCE(account_id, '') = COALESCE(?3, '')
                  AND key = ?4
                "#,
            )
            .bind(&ns.extension_id)
            .bind(&ns.source_instance_id)
            .bind(&ns.account_id)
            .bind(k)
            .execute(&mut *tx)
            .await
            .map_err(|e| UeeError::Internal(format!("KV remove_many delete failed: {e}")))?;
        }

        tx.commit()
            .await
            .map_err(|e| UeeError::Internal(format!("KV remove_many commit failed: {e}")))?;

        if freed > 0 {
            self.quotas
                .release(&ns.key(), QuotaDomain::ExtensionKv, freed)
                .await?;
        }
        Ok(())
    }

    /// Returns the highest `schema_version` recorded in `ns` (defaults to 1).
    pub async fn schema_version(&self, ns: &NamespaceIdentity) -> Result<i64, UeeError> {
        let ver: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT MAX(schema_version) FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV schema_version failed: {e}")))?
        .flatten();

        Ok(ver.unwrap_or(1))
    }

    /// Runs sequential `StorageMigration` steps whose `from_version` matches the current version.
    pub async fn run_migrations(
        &self,
        ns: &NamespaceIdentity,
        migrations: &[Box<dyn StorageMigration>],
    ) -> Result<i64, UeeError> {
        let mut current = self.schema_version(ns).await?;
        let mut sorted: Vec<&dyn StorageMigration> =
            migrations.iter().map(|m| m.as_ref()).collect();
        sorted.sort_by_key(|m| m.from_version());

        for migration in sorted {
            if migration.from_version() == current {
                let ctx = MigrationContext {
                    store: self,
                    namespace: ns,
                };
                migration.migrate(&ctx).await?;
                current = migration.to_version();
                sqlx::query(
                    r#"
                    UPDATE extension_storage
                    SET schema_version = ?4, updated_at = unixepoch()
                    WHERE extension_id = ?1
                      AND source_instance_id = ?2
                      AND COALESCE(account_id, '') = COALESCE(?3, '')
                    "#,
                )
                .bind(&ns.extension_id)
                .bind(&ns.source_instance_id)
                .bind(&ns.account_id)
                .bind(current)
                .execute(&self.pool)
                .await
                .map_err(|e| UeeError::Internal(format!("KV migration version update failed: {e}")))?;
            }
        }
        Ok(current)
    }

    async fn entry_byte_len(&self, ns: &NamespaceIdentity, key: &str) -> Result<u64, UeeError> {
        let row = sqlx::query(
            r#"
            SELECT LENGTH(value) AS val_len FROM extension_storage
            WHERE extension_id = ?1
              AND source_instance_id = ?2
              AND COALESCE(account_id, '') = COALESCE(?3, '')
              AND key = ?4
            "#,
        )
        .bind(&ns.extension_id)
        .bind(&ns.source_instance_id)
        .bind(&ns.account_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("KV len query failed: {e}")))?;

        Ok(row
            .map(|r| (key.len() as i64 + r.get::<i64, _>("val_len")).max(0) as u64)
            .unwrap_or(0))
    }
}
