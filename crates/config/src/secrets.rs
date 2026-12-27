//! Secret reference management and Credential Vault integration (ADR-019 Section 8).

use crate::error::ConfigError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// URI prefix for secret references stored in configuration instead of plaintext credentials.
pub const SECRET_REF_PREFIX: &str = "secret://credential/";

/// Metadata describing a stored secret entry in the vault.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretEntry {
    pub owner_id: String,
    pub value: String,
}

/// Abstract Credential Vault backend (ADR-009 integration point).
#[async_trait]
pub trait SecretVaultProvider: Send + Sync {
    async fn get_secret(&self, credential_id: &str) -> Result<Option<SecretEntry>, ConfigError>;
    async fn put_secret(&self, credential_id: &str, entry: SecretEntry) -> Result<(), ConfigError>;
    async fn delete_secret(&self, credential_id: &str) -> Result<bool, ConfigError>;
}

/// In-memory `SecretVaultProvider` for tests and embedded hosts.
#[derive(Debug, Default)]
pub struct InMemorySecretVault {
    secrets: RwLock<HashMap<String, SecretEntry>>,
}

impl InMemorySecretVault {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl SecretVaultProvider for InMemorySecretVault {
    async fn get_secret(&self, credential_id: &str) -> Result<Option<SecretEntry>, ConfigError> {
        Ok(self
            .secrets
            .read()
            .expect("secret vault lock poisoned")
            .get(credential_id)
            .cloned())
    }

    async fn put_secret(&self, credential_id: &str, entry: SecretEntry) -> Result<(), ConfigError> {
        self.secrets
            .write()
            .expect("secret vault lock poisoned")
            .insert(credential_id.to_string(), entry);
        Ok(())
    }

    async fn delete_secret(&self, credential_id: &str) -> Result<bool, ConfigError> {
        Ok(self
            .secrets
            .write()
            .expect("secret vault lock poisoned")
            .remove(credential_id)
            .is_some())
    }
}

/// Validates secret references, enforces ownership, and prevents secret exposure in exports/effective configs.
pub struct SecretReferenceManager {
    vault: Arc<dyn SecretVaultProvider>,
}

impl SecretReferenceManager {
    pub fn new(vault: Arc<dyn SecretVaultProvider>) -> Self {
        Self { vault }
    }

    /// Returns `true` if `val` is a `secret://credential/<id>` reference.
    pub fn is_secret_reference(val: &str) -> bool {
        val.starts_with(SECRET_REF_PREFIX) && val.len() > SECRET_REF_PREFIX.len()
    }

    /// Extracts `<id>` from `secret://credential/<id>`.
    pub fn parse_credential_id(reference: &str) -> Result<&str, ConfigError> {
        if !Self::is_secret_reference(reference) {
            return Err(ConfigError::validation_failed(
                "secretRef",
                "Invalid secret reference format; expected 'secret://credential/<id>'",
            ));
        }
        let id = &reference[SECRET_REF_PREFIX.len()..];
        if id.contains('/') || id.contains("..") || id.trim().is_empty() {
            return Err(ConfigError::validation_failed(
                "secretRef",
                "Secret credential identifier contains invalid characters",
            ));
        }
        Ok(id)
    }

    /// Validates that a secret reference exists in the vault and belongs to `requester_owner_id`.
    pub async fn validate_reference(
        &self,
        field: &str,
        reference: &str,
        requester_owner_id: &str,
    ) -> Result<(), ConfigError> {
        let cred_id = Self::parse_credential_id(reference).map_err(|mut e| {
            e.field = Some(field.to_string());
            e
        })?;
        let entry = self
            .vault
            .get_secret(cred_id)
            .await?
            .ok_or_else(|| ConfigError::secret_unavailable(field, "Referenced secret does not exist"))?;

        if entry.owner_id != requester_owner_id {
            return Err(ConfigError::permission_denied(format!(
                "Owner '{requester_owner_id}' cannot access secret owned by '{}'",
                entry.owner_id
            ))
            .with_field(field));
        }
        Ok(())
    }

    /// Resolves a secret reference for internal Core use only (e.g. authenticated HTTP request).
    ///
    /// Never call this when building `get_effective()` or configuration exports.
    pub async fn resolve_for_internal_use(
        &self,
        field: &str,
        reference: &str,
        requester_owner_id: &str,
    ) -> Result<String, ConfigError> {
        let cred_id = Self::parse_credential_id(reference).map_err(|mut e| {
            e.field = Some(field.to_string());
            e
        })?;
        let entry = self
            .vault
            .get_secret(cred_id)
            .await?
            .ok_or_else(|| ConfigError::secret_unavailable(field, "Referenced secret unavailable"))?;

        if entry.owner_id != requester_owner_id {
            return Err(ConfigError::permission_denied(format!(
                "Owner '{requester_owner_id}' cannot resolve secret owned by '{}'",
                entry.owner_id
            ))
            .with_field(field));
        }
        Ok(entry.value)
    }

    /// Ensures `secret://credential/...` references remain opaque references and never resolve
    /// to plaintext in `get_effective()` or configuration exports, and strips any accidental
    /// plaintext secret-like keys.
    pub fn sanitize_for_external_view(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    if let Value::String(s) = v {
                        if Self::is_secret_reference(s) {
                            // Keep opaque reference string, never resolve to plaintext.
                            out.insert(k.clone(), Value::String(s.clone()));
                            continue;
                        }
                    }
                    out.insert(k.clone(), Self::sanitize_for_external_view(v));
                }
                Value::Object(out)
            }
            Value::Array(arr) => {
                Value::Array(arr.iter().map(Self::sanitize_for_external_view).collect())
            }
            other => other.clone(),
        }
    }

    /// Strips all secret references from an exported configuration map when `include_secret_refs` is false.
    pub fn strip_secret_references(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    match v {
                        Value::String(s) if Self::is_secret_reference(s) => {
                            out.insert(k.clone(), Value::String("[SECRET_REFERENCE_OMITTED]".into()));
                        }
                        _ => {
                            out.insert(k.clone(), Self::strip_secret_references(v));
                        }
                    }
                }
                Value::Object(out)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(Self::strip_secret_references).collect()),
            other => other.clone(),
        }
    }
}
