//! Host-managed AuthenticationManager coordinating accounts, sessions, vault, cookies,
//! tokens, and broadcast events (ADR-009 Sections 2, 6, 12, 14, 15).

use crate::account_session::{Account, AccountManager, SessionManager};
use crate::cookies::CookieManager;
use crate::error::{AuthenticationError, AuthenticationErrorCode};
use crate::token::{TokenManager, TokenRecord, TokenRefresher};
use crate::types::{
    AuthenticationEvent, AuthenticationInput, AuthenticationMethod, AuthenticationResult,
    AuthenticationState,
};
use crate::vault::{CredentialReference, CredentialScope, CredentialVault, StoredSecret};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

/// Central host-managed authentication coordinator.
pub struct AuthenticationManager {
    vault: Arc<CredentialVault>,
    cookies: Arc<CookieManager>,
    accounts: Arc<AccountManager>,
    sessions: Arc<SessionManager>,
    tokens: Arc<TokenManager>,
    events: broadcast::Sender<AuthenticationEvent>,
    /// Tracks active `CredentialReference` per `account_id` internally (never exposed to extensions).
    account_creds: RwLock<HashMap<String, CredentialReference>>,
}

impl AuthenticationManager {
    pub fn new(pool: Option<SqlitePool>) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            vault: Arc::new(CredentialVault::in_memory(pool.clone())),
            cookies: Arc::new(CookieManager::new()),
            accounts: Arc::new(AccountManager::new(pool.clone())),
            sessions: Arc::new(SessionManager::new(pool)),
            tokens: Arc::new(TokenManager::new()),
            events: tx,
            account_creds: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_vault(pool: Option<SqlitePool>, vault: Arc<CredentialVault>) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            vault,
            cookies: Arc::new(CookieManager::new()),
            accounts: Arc::new(AccountManager::new(pool.clone())),
            sessions: Arc::new(SessionManager::new(pool)),
            tokens: Arc::new(TokenManager::new()),
            events: tx,
            account_creds: RwLock::new(HashMap::new()),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AuthenticationEvent> {
        self.events.subscribe()
    }

    pub fn vault(&self) -> &CredentialVault {
        &self.vault
    }

    pub fn cookies(&self) -> &CookieManager {
        &self.cookies
    }

    pub fn accounts(&self) -> &AccountManager {
        &self.accounts
    }

    pub fn sessions(&self) -> &SessionManager {
        &self.sessions
    }

    pub fn tokens(&self) -> &TokenManager {
        &self.tokens
    }

    /// Returns the current authentication state for `source_instance_id` without exposing secrets.
    pub async fn get_state(
        &self,
        source_instance_id: &str,
    ) -> Result<AuthenticationResult, AuthenticationError> {
        let active = self.accounts.get_active_account(source_instance_id).await?;
        match active {
            Some(acct) => Ok(AuthenticationResult {
                state: acct.state,
                account_id: Some(acct.id),
                authenticated_at: acct.last_authenticated_at,
                expires_at: None,
                error: None,
            }),
            None => Ok(AuthenticationResult {
                state: AuthenticationState::Unauthenticated,
                account_id: None,
                authenticated_at: None,
                expires_at: None,
                error: None,
            }),
        }
    }

    /// Executes login for `(extension_id, source_instance_id)`, persisting credentials securely
    /// and emitting `LoginStarted` -> `LoginCompleted` (or `LoginFailed`).
    pub async fn login(
        &self,
        extension_id: &str,
        source_instance_id: &str,
        label: &str,
        input: AuthenticationInput,
    ) -> Result<AuthenticationResult, AuthenticationError> {
        let _ = self.events.send(AuthenticationEvent::LoginStarted { account_id: None });

        let method = input.method();
        let account = self
            .accounts
            .add_account(
                source_instance_id,
                label,
                method,
                AuthenticationState::Authenticated,
            )
            .await?;

        let mut cred_ref: Option<CredentialReference> = None;
        let mut expires_at_str: Option<String> = None;

        match input {
            AuthenticationInput::None => {}
            AuthenticationInput::UsernamePassword { username, password } => {
                if username.is_empty() || password.is_empty() {
                    let err = AuthenticationError::new(
                        AuthenticationErrorCode::InvalidCredentials,
                        "Username and password must not be empty",
                        false,
                    );
                    let _ = self.accounts.remove_account(&account.id).await;
                    let _ = self.events.send(AuthenticationEvent::LoginFailed {
                        error: err.clone(),
                    });
                    return Err(err);
                }
                let r = self
                    .vault
                    .store(
                        "account",
                        &account.id,
                        method,
                        CredentialScope::Account,
                        &StoredSecret::UsernamePassword { username, password },
                    )
                    .await?;
                cred_ref = Some(r);
            }
            AuthenticationInput::Cookie { url, cookies } => {
                if let Err(err) = self.cookies.set_cookies(source_instance_id, &url, cookies) {
                    let _ = self.accounts.remove_account(&account.id).await;
                    let _ = self.events.send(AuthenticationEvent::LoginFailed {
                        error: err.clone(),
                    });
                    return Err(err);
                }
            }
            AuthenticationInput::BearerToken { token, expires_at } => {
                expires_at_str = expires_at.map(|e| e.to_string());
                self.tokens
                    .set_token(
                        &account.id,
                        TokenRecord {
                            access_token: token.clone(),
                            refresh_token: None,
                            expires_at,
                        },
                    )
                    .await;
                let r = self
                    .vault
                    .store(
                        "account",
                        &account.id,
                        method,
                        CredentialScope::Account,
                        &StoredSecret::BearerToken { token, expires_at },
                    )
                    .await?;
                cred_ref = Some(r);
            }
            AuthenticationInput::ApiKey { key, header_name } => {
                let r = self
                    .vault
                    .store(
                        "account",
                        &account.id,
                        method,
                        CredentialScope::Account,
                        &StoredSecret::ApiKey { key, header_name },
                    )
                    .await?;
                cred_ref = Some(r);
            }
            AuthenticationInput::OAuth2 {
                access_token,
                refresh_token,
                expires_at,
            } => {
                expires_at_str = expires_at.map(|e| e.to_string());
                self.tokens
                    .set_token(
                        &account.id,
                        TokenRecord {
                            access_token: access_token.clone(),
                            refresh_token: refresh_token.clone(),
                            expires_at,
                        },
                    )
                    .await;
                let r = self
                    .vault
                    .store(
                        "account",
                        &account.id,
                        method,
                        CredentialScope::Account,
                        &StoredSecret::OAuth2 {
                            access_token,
                            refresh_token,
                            expires_at,
                        },
                    )
                    .await?;
                cred_ref = Some(r);
            }
            AuthenticationInput::Custom { payload } => {
                let r = self
                    .vault
                    .store(
                        "account",
                        &account.id,
                        method,
                        CredentialScope::Account,
                        &StoredSecret::Custom {
                            payload_json: payload.to_string(),
                        },
                    )
                    .await?;
                cred_ref = Some(r);
            }
        }

        let cred_id_opt = cred_ref.as_ref().map(|r| r.credential_id.clone());
        if let Some(r) = cred_ref {
            if let Ok(mut guard) = self.account_creds.write() {
                guard.insert(account.id.clone(), r);
            }
        }

        self.sessions
            .create_session(
                extension_id,
                source_instance_id,
                Some(&account.id),
                cred_id_opt.as_deref(),
                expires_at_str.as_deref(),
            )
            .await?;

        self.accounts
            .set_active_account(source_instance_id, &account.id)
            .await?;

        let _ = self.events.send(AuthenticationEvent::LoginCompleted {
            account_id: account.id.clone(),
        });

        Ok(AuthenticationResult {
            state: AuthenticationState::Authenticated,
            account_id: Some(account.id),
            authenticated_at: account.last_authenticated_at,
            expires_at: expires_at_str,
            error: None,
        })
    }

    /// Performs single-flight token refresh for `account_id` and emits `TokenRefreshed`.
    pub async fn refresh(
        &self,
        account_id: &str,
        refresher: &dyn TokenRefresher,
    ) -> Result<AuthenticationResult, AuthenticationError> {
        let updated = self.tokens.ensure_fresh(account_id, refresher).await?;
        let r = self
            .vault
            .store(
                "account",
                account_id,
                AuthenticationMethod::OAuth2,
                CredentialScope::Account,
                &StoredSecret::OAuth2 {
                    access_token: updated.access_token,
                    refresh_token: updated.refresh_token,
                    expires_at: updated.expires_at,
                },
            )
            .await?;

        if let Ok(mut guard) = self.account_creds.write() {
            guard.insert(account_id.to_string(), r);
        }

        self.accounts
            .update_state(account_id, AuthenticationState::Authenticated)
            .await?;

        let _ = self.events.send(AuthenticationEvent::TokenRefreshed {
            account_id: account_id.to_string(),
        });

        Ok(AuthenticationResult {
            state: AuthenticationState::Authenticated,
            account_id: Some(account_id.to_string()),
            authenticated_at: None,
            expires_at: updated.expires_at.map(|e| e.to_string()),
            error: None,
        })
    }

    /// Logs out `account_id`: revokes sessions, deletes local credentials & tokens,
    /// clears cookies for `source_instance_id`, and emits `LogoutCompleted`.
    pub async fn logout(
        &self,
        source_instance_id: &str,
        account_id: &str,
    ) -> Result<(), AuthenticationError> {
        self.sessions.revoke_account_sessions(account_id).await?;
        self.tokens.remove_token(account_id).await;

        let cred_ref = self
            .account_creds
            .write()
            .ok()
            .and_then(|mut g| g.remove(account_id));
        if let Some(r) = cred_ref {
            let _ = self.vault.delete(&r.credential_id).await;
        }

        self.cookies.clear_cookies(source_instance_id)?;
        self.accounts
            .update_state(account_id, AuthenticationState::Revoked)
            .await?;

        let _ = self.events.send(AuthenticationEvent::LogoutCompleted {
            account_id: account_id.to_string(),
        });
        Ok(())
    }

    pub async fn get_accounts(
        &self,
        source_instance_id: &str,
    ) -> Result<Vec<Account>, AuthenticationError> {
        self.accounts.list_accounts(source_instance_id).await
    }

    pub async fn get_active_account(
        &self,
        source_instance_id: &str,
    ) -> Result<Option<Account>, AuthenticationError> {
        self.accounts.get_active_account(source_instance_id).await
    }
}
