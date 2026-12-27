//! Multi-account and session lifecycle management (ADR-009 Sections 11, 13, 14, 17).

use crate::error::{AuthenticationError, AuthenticationErrorCode};
use crate::types::{AuthenticationMethod, AuthenticationState};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::sync::RwLock;
use uuid::Uuid;

/// Account model (never contains passwords, tokens, or cookies).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub source_instance_id: String,
    pub label: String,
    pub authentication_method: AuthenticationMethod,
    pub state: AuthenticationState,
    pub created_at: String,
    pub last_authenticated_at: Option<String>,
}

/// Active or historical session record.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub extension_id: String,
    pub source_instance_id: String,
    pub account_id: Option<String>,
    pub credential_reference: Option<String>,
    pub state: AuthenticationState,
    pub created_at: String,
    pub expires_at: Option<String>,
}

/// Manages accounts per source instance (in-memory + optional SQLite persistence).
pub struct AccountManager {
    pool: Option<SqlitePool>,
    active_by_instance: RwLock<HashMap<String, String>>,
    memory_accounts: RwLock<HashMap<String, Account>>,
}

impl AccountManager {
    pub fn new(pool: Option<SqlitePool>) -> Self {
        Self {
            pool,
            active_by_instance: RwLock::new(HashMap::new()),
            memory_accounts: RwLock::new(HashMap::new()),
        }
    }

    pub async fn add_account(
        &self,
        source_instance_id: &str,
        label: &str,
        method: AuthenticationMethod,
        state: AuthenticationState,
    ) -> Result<Account, AuthenticationError> {
        let now = now_iso();
        let account = Account {
            id: format!("acct-{}", Uuid::new_v4()),
            source_instance_id: source_instance_id.to_string(),
            label: label.to_string(),
            authentication_method: method,
            state,
            created_at: now.clone(),
            last_authenticated_at: if state == AuthenticationState::Authenticated {
                Some(now)
            } else {
                None
            },
        };

        if let Some(ref pool) = self.pool {
            sqlx::query(
                r#"
                INSERT INTO accounts
                    (id, source_instance_id, label, authentication_method, state, created_at, last_authenticated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
            )
            .bind(&account.id)
            .bind(&account.source_instance_id)
            .bind(&account.label)
            .bind(account.authentication_method.as_str())
            .bind(account.state.as_str())
            .bind(&account.created_at)
            .bind(&account.last_authenticated_at)
            .execute(pool)
            .await
            .map_err(|e| storage_err(format!("Failed inserting account: {e}")))?;
        } else {
            self.memory_accounts
                .write()
                .map_err(|_| lock_err())?
                .insert(account.id.clone(), account.clone());
        }

        // Auto-select as active if no active account yet for this source instance
        let mut active = self.active_by_instance.write().map_err(|_| lock_err())?;
        active
            .entry(source_instance_id.to_string())
            .or_insert_with(|| account.id.clone());

        Ok(account)
    }

    pub async fn list_accounts(
        &self,
        source_instance_id: &str,
    ) -> Result<Vec<Account>, AuthenticationError> {
        if let Some(ref pool) = self.pool {
            let rows = sqlx::query(
                r#"
                SELECT id, source_instance_id, label, authentication_method, state, created_at, last_authenticated_at
                FROM accounts
                WHERE source_instance_id = ?1
                ORDER BY created_at ASC
                "#,
            )
            .bind(source_instance_id)
            .fetch_all(pool)
            .await
            .map_err(|e| storage_err(format!("Failed listing accounts: {e}")))?;

            Ok(rows
                .into_iter()
                .map(|r| {
                    let method_raw: String = r.get("authentication_method");
                    let state_raw: String = r.get("state");
                    Account {
                        id: r.get("id"),
                        source_instance_id: r.get("source_instance_id"),
                        label: r.get("label"),
                        authentication_method: AuthenticationMethod::from_str_name(&method_raw)
                            .unwrap_or(AuthenticationMethod::Custom),
                        state: AuthenticationState::from_str_name(&state_raw)
                            .unwrap_or(AuthenticationState::Error),
                        created_at: r.get("created_at"),
                        last_authenticated_at: r.get("last_authenticated_at"),
                    }
                })
                .collect())
        } else {
            let guard = self.memory_accounts.read().map_err(|_| lock_err())?;
            Ok(guard
                .values()
                .filter(|a| a.source_instance_id == source_instance_id)
                .cloned()
                .collect())
        }
    }

    pub async fn update_state(
        &self,
        account_id: &str,
        state: AuthenticationState,
    ) -> Result<(), AuthenticationError> {
        if let Some(ref pool) = self.pool {
            sqlx::query("UPDATE accounts SET state = ?2 WHERE id = ?1")
                .bind(account_id)
                .bind(state.as_str())
                .execute(pool)
                .await
                .map_err(|e| storage_err(format!("Failed updating account state: {e}")))?;
        } else if let Some(acct) = self
            .memory_accounts
            .write()
            .map_err(|_| lock_err())?
            .get_mut(account_id)
        {
            acct.state = state;
        }
        Ok(())
    }

    pub async fn remove_account(&self, account_id: &str) -> Result<(), AuthenticationError> {
        if let Some(ref pool) = self.pool {
            sqlx::query("DELETE FROM accounts WHERE id = ?1")
                .bind(account_id)
                .execute(pool)
                .await
                .map_err(|e| storage_err(format!("Failed removing account: {e}")))?;
        } else {
            self.memory_accounts
                .write()
                .map_err(|_| lock_err())?
                .remove(account_id);
        }

        let mut active = self.active_by_instance.write().map_err(|_| lock_err())?;
        active.retain(|_, v| v != account_id);
        Ok(())
    }

    pub async fn set_active_account(
        &self,
        source_instance_id: &str,
        account_id: &str,
    ) -> Result<(), AuthenticationError> {
        let accounts = self.list_accounts(source_instance_id).await?;
        if !accounts.iter().any(|a| a.id == account_id) {
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::AuthRequired,
                format!("Account '{account_id}' not found for instance '{source_instance_id}'"),
                false,
            ));
        }
        self.active_by_instance
            .write()
            .map_err(|_| lock_err())?
            .insert(source_instance_id.to_string(), account_id.to_string());
        Ok(())
    }

    pub async fn get_active_account(
        &self,
        source_instance_id: &str,
    ) -> Result<Option<Account>, AuthenticationError> {
        let active_id = self
            .active_by_instance
            .read()
            .map_err(|_| lock_err())?
            .get(source_instance_id)
            .cloned();
        let Some(id) = active_id else {
            return Ok(None);
        };
        let accounts = self.list_accounts(source_instance_id).await?;
        Ok(accounts.into_iter().find(|a| a.id == id))
    }
}

/// Manages active sessions and revocation (in-memory + optional SQLite persistence).
pub struct SessionManager {
    pool: Option<SqlitePool>,
    memory_sessions: RwLock<HashMap<String, Session>>,
}

impl SessionManager {
    pub fn new(pool: Option<SqlitePool>) -> Self {
        Self {
            pool,
            memory_sessions: RwLock::new(HashMap::new()),
        }
    }

    pub async fn create_session(
        &self,
        extension_id: &str,
        source_instance_id: &str,
        account_id: Option<&str>,
        credential_reference: Option<&str>,
        expires_at: Option<&str>,
    ) -> Result<Session, AuthenticationError> {
        let session = Session {
            id: format!("sess-{}", Uuid::new_v4()),
            extension_id: extension_id.to_string(),
            source_instance_id: source_instance_id.to_string(),
            account_id: account_id.map(str::to_string),
            credential_reference: credential_reference.map(str::to_string),
            state: AuthenticationState::Authenticated,
            created_at: now_iso(),
            expires_at: expires_at.map(str::to_string),
        };

        if let Some(ref pool) = self.pool {
            sqlx::query(
                r#"
                INSERT INTO sessions
                    (id, extension_id, account_id, source_instance_id, credential_reference, state, expires_at, created_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                "#,
            )
            .bind(&session.id)
            .bind(&session.extension_id)
            .bind(&session.account_id)
            .bind(&session.source_instance_id)
            .bind(&session.credential_reference)
            .bind(session.state.as_str())
            .bind(&session.expires_at)
            .bind(&session.created_at)
            .execute(pool)
            .await
            .map_err(|e| storage_err(format!("Failed creating session: {e}")))?;
        } else {
            self.memory_sessions
                .write()
                .map_err(|_| lock_err())?
                .insert(session.id.clone(), session.clone());
        }

        Ok(session)
    }

    pub async fn get_session(&self, session_id: &str) -> Result<Option<Session>, AuthenticationError> {
        if let Some(ref pool) = self.pool {
            let row = sqlx::query(
                r#"
                SELECT id, extension_id, account_id, source_instance_id, credential_reference, state, expires_at, created_at
                FROM sessions WHERE id = ?1
                "#,
            )
            .bind(session_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| storage_err(format!("Failed getting session: {e}")))?;

            Ok(row.map(|r| {
                let state_raw: String = r.get("state");
                Session {
                    id: r.get("id"),
                    extension_id: r.get("extension_id"),
                    source_instance_id: r.get("source_instance_id"),
                    account_id: r.get("account_id"),
                    credential_reference: r.get("credential_reference"),
                    state: AuthenticationState::from_str_name(&state_raw)
                        .unwrap_or(AuthenticationState::Error),
                    created_at: r.get("created_at"),
                    expires_at: r.get("expires_at"),
                }
            }))
        } else {
            Ok(self
                .memory_sessions
                .read()
                .map_err(|_| lock_err())?
                .get(session_id)
                .cloned())
        }
    }

    pub async fn list_sessions_for_account(
        &self,
        account_id: &str,
    ) -> Result<Vec<Session>, AuthenticationError> {
        if let Some(ref pool) = self.pool {
            let rows = sqlx::query(
                r#"
                SELECT id, extension_id, account_id, source_instance_id, credential_reference, state, expires_at, created_at
                FROM sessions WHERE account_id = ?1
                "#,
            )
            .bind(account_id)
            .fetch_all(pool)
            .await
            .map_err(|e| storage_err(format!("Failed listing sessions: {e}")))?;

            Ok(rows
                .into_iter()
                .map(|r| {
                    let state_raw: String = r.get("state");
                    Session {
                        id: r.get("id"),
                        extension_id: r.get("extension_id"),
                        source_instance_id: r.get("source_instance_id"),
                        account_id: r.get("account_id"),
                        credential_reference: r.get("credential_reference"),
                        state: AuthenticationState::from_str_name(&state_raw)
                            .unwrap_or(AuthenticationState::Error),
                        created_at: r.get("created_at"),
                        expires_at: r.get("expires_at"),
                    }
                })
                .collect())
        } else {
            Ok(self
                .memory_sessions
                .read()
                .map_err(|_| lock_err())?
                .values()
                .filter(|s| s.account_id.as_deref() == Some(account_id))
                .cloned()
                .collect())
        }
    }

    /// Revokes a single session by ID.
    pub async fn revoke_session(&self, session_id: &str) -> Result<(), AuthenticationError> {
        if let Some(ref pool) = self.pool {
            sqlx::query("UPDATE sessions SET state = 'revoked' WHERE id = ?1")
                .bind(session_id)
                .execute(pool)
                .await
                .map_err(|e| storage_err(format!("Failed revoking session: {e}")))?;
        } else if let Some(s) = self
            .memory_sessions
            .write()
            .map_err(|_| lock_err())?
            .get_mut(session_id)
        {
            s.state = AuthenticationState::Revoked;
        }
        Ok(())
    }

    /// Revokes all sessions belonging to `account_id`.
    pub async fn revoke_account_sessions(&self, account_id: &str) -> Result<(), AuthenticationError> {
        if let Some(ref pool) = self.pool {
            sqlx::query("UPDATE sessions SET state = 'revoked' WHERE account_id = ?1")
                .bind(account_id)
                .execute(pool)
                .await
                .map_err(|e| storage_err(format!("Failed revoking account sessions: {e}")))?;
        } else {
            for s in self
                .memory_sessions
                .write()
                .map_err(|_| lock_err())?
                .values_mut()
                .filter(|s| s.account_id.as_deref() == Some(account_id))
            {
                s.state = AuthenticationState::Revoked;
            }
        }
        Ok(())
    }
}

fn storage_err(msg: String) -> AuthenticationError {
    AuthenticationError::new(AuthenticationErrorCode::CredentialStorageError, msg, true)
}

fn lock_err() -> AuthenticationError {
    AuthenticationError::new(
        AuthenticationErrorCode::CredentialStorageError,
        "Account/session lock poisoned",
        false,
    )
}

fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.to_string()
}
