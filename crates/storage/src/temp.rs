//! Runtime temporary storage manager with namespace isolation and quota enforcement (ADR-010 Section 3.5).

use crate::namespace::{NamespaceIdentity, NamespaceManager, StorageDomain};
use crate::quota::{QuotaDomain, QuotaManager};
use std::path::PathBuf;
use uee_core::UeeError;

/// Manages scoped temporary files for an extension runtime.
#[derive(Clone)]
pub struct TempStorageManager {
    namespaces: NamespaceManager,
    quotas: QuotaManager,
}

impl TempStorageManager {
    pub fn new(namespaces: NamespaceManager, quotas: QuotaManager) -> Self {
        Self { namespaces, quotas }
    }

    pub async fn write_temp(
        &self,
        ns: &NamespaceIdentity,
        relative_path: &str,
        data: &[u8],
    ) -> Result<PathBuf, UeeError> {
        let target = self
            .namespaces
            .resolve_extension_path(ns, StorageDomain::Temp, relative_path)?;
        let new_len = data.len() as u64;
        let existing_len = match tokio::fs::metadata(&target).await {
            Ok(m) => m.len(),
            Err(_) => 0,
        };

        if new_len > existing_len {
            self.quotas
                .check_and_reserve(&ns.key(), QuotaDomain::RuntimeTemp, new_len - existing_len)
                .await?;
        } else if existing_len > new_len {
            self.quotas
                .release(&ns.key(), QuotaDomain::RuntimeTemp, existing_len - new_len)
                .await?;
        }

        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed creating temp dir: {e}")))?;
        }
        tokio::fs::write(&target, data)
            .await
            .map_err(|e| UeeError::Internal(format!("Failed writing temp file: {e}")))?;
        Ok(target)
    }

    pub async fn read_temp(
        &self,
        ns: &NamespaceIdentity,
        relative_path: &str,
    ) -> Result<Vec<u8>, UeeError> {
        let target = self
            .namespaces
            .resolve_extension_path(ns, StorageDomain::Temp, relative_path)?;
        tokio::fs::read(&target).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                UeeError::NotFound(format!("Temp file not found: '{relative_path}'"))
            } else {
                UeeError::Internal(format!("Failed reading temp file: {e}"))
            }
        })
    }

    pub async fn remove_temp(
        &self,
        ns: &NamespaceIdentity,
        relative_path: &str,
    ) -> Result<(), UeeError> {
        let target = self
            .namespaces
            .resolve_extension_path(ns, StorageDomain::Temp, relative_path)?;
        if let Ok(meta) = tokio::fs::metadata(&target).await {
            let len = meta.len();
            tokio::fs::remove_file(&target)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed removing temp file: {e}")))?;
            self.quotas
                .release(&ns.key(), QuotaDomain::RuntimeTemp, len)
                .await?;
        }
        Ok(())
    }

    /// Cleans up all temporary files for `ns` (e.g., on runtime stop) and resets quota usage.
    pub async fn cleanup_namespace(&self, ns: &NamespaceIdentity) -> Result<(), UeeError> {
        let dir = self.namespaces.extension_dir(ns, StorageDomain::Temp)?;
        if dir.exists() {
            tokio::fs::remove_dir_all(&dir)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed cleaning temp namespace: {e}")))?;
        }
        self.quotas
            .set_usage(&ns.key(), QuotaDomain::RuntimeTemp, 0)
            .await?;
        Ok(())
    }
}
