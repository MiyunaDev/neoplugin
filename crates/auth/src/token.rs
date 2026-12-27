//! Concurrency-safe (single-flight) Token Manager (ADR-009 Section 18).

use crate::error::{AuthenticationError, AuthenticationErrorCode};
use async_trait::async_trait;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

/// Token pair managed by `TokenManager`. `Debug` redacts all secret values.
#[derive(Clone)]
pub struct TokenRecord {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
}

impl fmt::Debug for TokenRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenRecord")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl TokenRecord {
    pub fn is_expired_at(&self, now_secs: i64) -> bool {
        self.expires_at.map(|exp| now_secs >= exp).unwrap_or(false)
    }
}

/// Pluggable refresh callback used by `TokenManager`.
#[async_trait]
pub trait TokenRefresher: Send + Sync {
    async fn refresh(
        &self,
        account_id: &str,
        refresh_token: &str,
    ) -> Result<TokenRecord, AuthenticationError>;
}

/// Manages access/refresh tokens with single-flight per-account refresh locking.
pub struct TokenManager {
    tokens: Arc<Mutex<HashMap<String, TokenRecord>>>,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl Default for TokenManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TokenManager {
    pub fn new() -> Self {
        Self {
            tokens: Arc::new(Mutex::new(HashMap::new())),
            locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn set_token(&self, account_id: &str, record: TokenRecord) {
        self.tokens
            .lock()
            .await
            .insert(account_id.to_string(), record);
    }

    pub async fn get_token(&self, account_id: &str) -> Option<TokenRecord> {
        self.tokens.lock().await.get(account_id).cloned()
    }

    pub async fn remove_token(&self, account_id: &str) {
        self.tokens.lock().await.remove(account_id);
    }

    /// Returns a valid token for `account_id`, coalescing concurrent refresh calls
    /// into a single `refresher.refresh(...)` invocation.
    pub async fn ensure_fresh(
        &self,
        account_id: &str,
        refresher: &dyn TokenRefresher,
    ) -> Result<TokenRecord, AuthenticationError> {
        self.ensure_fresh_at(account_id, refresher, now_epoch_secs())
            .await
    }

    pub async fn ensure_fresh_at(
        &self,
        account_id: &str,
        refresher: &dyn TokenRefresher,
        now_secs: i64,
    ) -> Result<TokenRecord, AuthenticationError> {
        if let Some(tok) = self.get_token(account_id).await {
            if !tok.is_expired_at(now_secs) {
                return Ok(tok);
            }
        }

        let acct_lock = {
            let mut locks = self.locks.lock().await;
            locks
                .entry(account_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };

        let _guard = acct_lock.lock().await;

        // Re-check after acquiring per-account lock in case another task already refreshed it
        let current = self.get_token(account_id).await.ok_or_else(|| {
            AuthenticationError::new(
                AuthenticationErrorCode::AuthRequired,
                format!("No token stored for account '{account_id}'"),
                false,
            )
        })?;

        if !current.is_expired_at(now_secs) {
            return Ok(current);
        }

        let refresh_tok = current.refresh_token.as_deref().ok_or_else(|| {
            AuthenticationError::new(
                AuthenticationErrorCode::TokenExpired,
                format!("Token expired and no refresh token for '{account_id}'"),
                false,
            )
        })?;

        let updated = refresher.refresh(account_id, refresh_tok).await?;
        self.set_token(account_id, updated.clone()).await;
        Ok(updated)
    }
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
