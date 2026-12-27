//! Credential Vault and CredentialBackend abstraction (ADR-009 Section 7).

use crate::error::{AuthenticationError, AuthenticationErrorCode};
use crate::types::AuthenticationMethod;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};
use uuid::Uuid;

/// Ownership scope for a stored credential reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialScope {
    SourceInstance,
    Account,
}

impl CredentialScope {
    pub fn as_str(self) -> &'static str {
        match self {
            CredentialScope::SourceInstance => "source_instance",
            CredentialScope::Account => "account",
        }
    }
}

/// Non-secret reference returned to extensions (ADR-009 Section 7.3).
/// Extensions cannot use this to read raw secrets directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialReference {
    pub credential_id: String,
    #[serde(rename = "type")]
    pub method: AuthenticationMethod,
    pub scope: CredentialScope,
}

/// Internal secret payload stored encrypted inside `CredentialVault`.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredSecret {
    UsernamePassword {
        username: String,
        password: String,
    },
    BearerToken {
        token: String,
        expires_at: Option<i64>,
    },
    ApiKey {
        key: String,
        header_name: Option<String>,
    },
    OAuth2 {
        access_token: String,
        refresh_token: Option<String>,
        expires_at: Option<i64>,
    },
    Custom {
        payload_json: String,
    },
}

impl fmt::Debug for StoredSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StoredSecret([REDACTED])")
    }
}

/// Platform-agnostic secure storage backend abstraction (ADR-009 Section 7.2).
#[async_trait]
pub trait CredentialBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;

    async fn store_secret(
        &self,
        credential_id: &str,
        plaintext: &[u8],
    ) -> Result<(), AuthenticationError>;

    async fn load_secret(
        &self,
        credential_id: &str,
    ) -> Result<Option<Vec<u8>>, AuthenticationError>;

    async fn delete_secret(&self, credential_id: &str) -> Result<(), AuthenticationError>;
}

/// Encrypted in-memory fallback backend (encrypts & authenticates secrets at rest in memory).
pub struct InMemoryEncryptedBackend {
    master_key: [u8; 32],
    entries: RwLock<HashMap<String, Vec<u8>>>,
}

impl InMemoryEncryptedBackend {
    pub fn new_ephemeral() -> Self {
        let seed = Uuid::new_v4();
        let mut hasher = Sha256::new();
        hasher.update(seed.as_bytes());
        hasher.update(b"uee-vault-ephemeral-key");
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Self {
            master_key: key,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_key(master_key: [u8; 32]) -> Self {
        Self {
            master_key,
            entries: RwLock::new(HashMap::new()),
        }
    }

    fn seal(&self, nonce: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
        let mut ciphertext = xor_keystream(&self.master_key, nonce, plaintext);
        let tag = compute_mac(&self.master_key, nonce, &ciphertext);
        let mut out = Vec::with_capacity(16 + 32 + ciphertext.len());
        out.extend_from_slice(nonce);
        out.extend_from_slice(&tag);
        out.append(&mut ciphertext);
        out
    }

    fn open(&self, blob: &[u8]) -> Result<Vec<u8>, AuthenticationError> {
        if blob.len() < 48 {
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Corrupted encrypted credential payload",
                false,
            ));
        }
        let nonce: [u8; 16] = blob[0..16].try_into().map_err(|_| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Invalid credential nonce",
                false,
            )
        })?;
        let tag = &blob[16..48];
        let ciphertext = &blob[48..];
        let expected_tag = compute_mac(&self.master_key, &nonce, ciphertext);
        if tag != expected_tag {
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Credential integrity check failed",
                false,
            ));
        }
        Ok(xor_keystream(&self.master_key, &nonce, ciphertext))
    }
}

#[async_trait]
impl CredentialBackend for InMemoryEncryptedBackend {
    fn backend_name(&self) -> &'static str {
        "in_memory_encrypted"
    }

    async fn store_secret(
        &self,
        credential_id: &str,
        plaintext: &[u8],
    ) -> Result<(), AuthenticationError> {
        let nonce_uuid = Uuid::new_v4();
        let nonce = *nonce_uuid.as_bytes();
        let sealed = self.seal(&nonce, plaintext);
        let mut guard = self.entries.write().map_err(|_| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Vault lock poisoned",
                false,
            )
        })?;
        guard.insert(credential_id.to_string(), sealed);
        Ok(())
    }

    async fn load_secret(
        &self,
        credential_id: &str,
    ) -> Result<Option<Vec<u8>>, AuthenticationError> {
        let guard = self.entries.read().map_err(|_| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Vault lock poisoned",
                false,
            )
        })?;
        match guard.get(credential_id) {
            Some(blob) => self.open(blob).map(Some),
            None => Ok(None),
        }
    }

    async fn delete_secret(&self, credential_id: &str) -> Result<(), AuthenticationError> {
        let mut guard = self.entries.write().map_err(|_| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "Vault lock poisoned",
                false,
            )
        })?;
        guard.remove(credential_id);
        Ok(())
    }
}

/// Host-managed Credential Vault. Never exposes raw secrets to extensions.
#[derive(Clone)]
pub struct CredentialVault {
    backend: Arc<dyn CredentialBackend>,
    pool: Option<SqlitePool>,
}

impl CredentialVault {
    pub fn new(backend: Arc<dyn CredentialBackend>, pool: Option<SqlitePool>) -> Self {
        Self { backend, pool }
    }

    pub fn in_memory(pool: Option<SqlitePool>) -> Self {
        Self::new(Arc::new(InMemoryEncryptedBackend::new_ephemeral()), pool)
    }

    /// Stores `secret` in the secure backend and records its non-secret reference.
    pub async fn store(
        &self,
        owner_type: &str,
        owner_id: &str,
        method: AuthenticationMethod,
        scope: CredentialScope,
        secret: &StoredSecret,
    ) -> Result<CredentialReference, AuthenticationError> {
        let credential_id = format!("cred-{}", Uuid::new_v4());
        let plaintext = serde_json::to_vec(secret).map_err(|e| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                format!("Failed serializing secret: {e}"),
                false,
            )
        })?;

        self.backend.store_secret(&credential_id, &plaintext).await?;

        if let Some(ref pool) = self.pool {
            sqlx::query(
                r#"
                INSERT INTO credential_references (id, owner_type, owner_id, backend, created_at)
                VALUES (?1, ?2, ?3, ?4, datetime('now'))
                "#,
            )
            .bind(&credential_id)
            .bind(owner_type)
            .bind(owner_id)
            .bind(self.backend.backend_name())
            .execute(pool)
            .await
            .map_err(|e| {
                AuthenticationError::new(
                    AuthenticationErrorCode::CredentialStorageError,
                    format!("Failed recording credential reference: {e}"),
                    true,
                )
            })?;
        }

        Ok(CredentialReference {
            credential_id,
            method,
            scope,
        })
    }

    /// Resolves a `CredentialReference` to its `StoredSecret` for internal host services only.
    pub async fn resolve_internal(
        &self,
        reference: &CredentialReference,
    ) -> Result<StoredSecret, AuthenticationError> {
        let bytes = self
            .backend
            .load_secret(&reference.credential_id)
            .await?
            .ok_or_else(|| {
                AuthenticationError::new(
                    AuthenticationErrorCode::AuthRequired,
                    format!("Credential '{}' not found", reference.credential_id),
                    false,
                )
            })?;
        serde_json::from_slice(&bytes).map_err(|e| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                format!("Failed deserializing credential: {e}"),
                false,
            )
        })
    }

    /// Deletes a credential from both the secure backend and the `credential_references` table.
    pub async fn delete(&self, credential_id: &str) -> Result<(), AuthenticationError> {
        self.backend.delete_secret(credential_id).await?;
        if let Some(ref pool) = self.pool {
            sqlx::query("DELETE FROM credential_references WHERE id = ?1")
                .bind(credential_id)
                .execute(pool)
                .await
                .map_err(|e| {
                    AuthenticationError::new(
                        AuthenticationErrorCode::CredentialStorageError,
                        format!("Failed deleting credential reference: {e}"),
                        true,
                    )
                })?;
        }
        Ok(())
    }
}

fn xor_keystream(key: &[u8; 32], nonce: &[u8; 16], input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut counter: u64 = 0;
    let mut offset = 0;
    while offset < input.len() {
        let mut hasher = Sha256::new();
        hasher.update(key);
        hasher.update(nonce);
        hasher.update(counter.to_le_bytes());
        let block = hasher.finalize();
        let chunk_len = (input.len() - offset).min(32);
        for i in 0..chunk_len {
            out.push(input[offset + i] ^ block[i]);
        }
        offset += chunk_len;
        counter += 1;
    }
    out
}

fn compute_mac(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"uee-vault-mac:");
    hasher.update(key);
    hasher.update(nonce);
    hasher.update(data);
    let digest = hasher.finalize();
    let mut tag = [0u8; 32];
    tag.copy_from_slice(&digest);
    tag
}
