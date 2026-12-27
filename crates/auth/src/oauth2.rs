//! OAuth2 Provider with Authorization Code + PKCE S256 + state verification + refresh (ADR-009 Section 10).

use crate::error::{AuthenticationError, AuthenticationErrorCode};
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};
use url::Url;
use uuid::Uuid;

/// OAuth2 client configuration (ADR-009 Section 10.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuth2Configuration {
    pub client_id: String,
    pub authorization_url: String,
    pub token_url: String,
    pub scopes: Vec<String>,
    pub redirect_uri: String,
    #[serde(default = "default_true")]
    pub use_pkce: bool,
}

fn default_true() -> bool {
    true
}

/// PKCE S256 challenge & verifier pair.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PkceChallenge {
    pub code_verifier: String,
    pub code_challenge: String,
    pub method: String,
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("code_verifier", &"[REDACTED]")
            .field("code_challenge", &self.code_challenge)
            .field("method", &self.method)
            .finish()
    }
}

impl PkceChallenge {
    /// Generates a new S256 PKCE verifier and challenge.
    pub fn generate_s256() -> Self {
        let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Self::from_verifier(verifier)
    }

    /// Computes S256 challenge `BASE64URL_NOPAD(SHA256(verifier))` from a given verifier.
    pub fn from_verifier(verifier: String) -> Self {
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest);
        Self {
            code_verifier: verifier,
            code_challenge: challenge,
            method: "S256".to_string(),
        }
    }
}

/// Prepared authorization request returned to the host application.
#[derive(Debug, Clone)]
pub struct OAuthAuthorizationRequest {
    pub authorization_url: String,
    pub state: String,
    pub pkce: Option<PkceChallenge>,
}

/// Callback parameters received from the system browser / OAuth redirect.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthCallbackParams {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// Token response returned from an OAuth2 token endpoint.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthTokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
    pub token_type: Option<String>,
}

impl fmt::Debug for OAuthTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokenResponse")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires_in", &self.expires_in)
            .field("token_type", &self.token_type)
            .finish()
    }
}

/// Abstracts HTTP token exchange/refresh/revocation calls for testability and host integration.
#[async_trait]
pub trait OAuthHttpTransport: Send + Sync {
    async fn post_form(
        &self,
        url: &str,
        params: &HashMap<String, String>,
    ) -> Result<OAuthTokenResponse, AuthenticationError>;

    async fn revoke(
        &self,
        _revocation_url: &str,
        _token: &str,
    ) -> Result<(), AuthenticationError> {
        Ok(())
    }
}

#[derive(Clone)]
struct PendingAuthState {
    config: OAuth2Configuration,
    pkce_verifier: Option<String>,
}

/// Host-managed OAuth2 Provider supporting Auth Code + PKCE S256 + state verification + refresh.
pub struct OAuth2Provider {
    transport: Arc<dyn OAuthHttpTransport>,
    pending: RwLock<HashMap<String, PendingAuthState>>,
}

impl OAuth2Provider {
    pub fn new(transport: Arc<dyn OAuthHttpTransport>) -> Self {
        Self {
            transport,
            pending: RwLock::new(HashMap::new()),
        }
    }

    /// Initiates an OAuth2 authorization request, generating state and optional PKCE S256.
    pub fn authorize(
        &self,
        config: OAuth2Configuration,
    ) -> Result<OAuthAuthorizationRequest, AuthenticationError> {
        let mut parsed = Url::parse(&config.authorization_url).map_err(|e| {
            AuthenticationError::new(
                AuthenticationErrorCode::OauthProviderError,
                format!("Invalid authorization_url: {e}"),
                false,
            )
        })?;

        let state = Uuid::new_v4().to_string();
        let pkce = if config.use_pkce {
            Some(PkceChallenge::generate_s256())
        } else {
            None
        };

        {
            let mut pairs = parsed.query_pairs_mut();
            pairs.append_pair("response_type", "code");
            pairs.append_pair("client_id", &config.client_id);
            pairs.append_pair("redirect_uri", &config.redirect_uri);
            pairs.append_pair("state", &state);
            if !config.scopes.is_empty() {
                pairs.append_pair("scope", &config.scopes.join(" "));
            }
            if let Some(ref p) = pkce {
                pairs.append_pair("code_challenge", &p.code_challenge);
                pairs.append_pair("code_challenge_method", &p.method);
            }
        }

        let mut guard = self.pending.write().map_err(|_| {
            AuthenticationError::new(
                AuthenticationErrorCode::CredentialStorageError,
                "OAuth pending state lock poisoned",
                false,
            )
        })?;
        guard.insert(
            state.clone(),
            PendingAuthState {
                config,
                pkce_verifier: pkce.as_ref().map(|p| p.code_verifier.clone()),
            },
        );

        Ok(OAuthAuthorizationRequest {
            authorization_url: parsed.to_string(),
            state,
            pkce,
        })
    }

    /// Verifies the callback `state`, handles cancellation/errors, and exchanges the code for tokens.
    pub async fn complete_authorization(
        &self,
        callback: OAuthCallbackParams,
    ) -> Result<OAuthTokenResponse, AuthenticationError> {
        let state = callback.state.as_deref().ok_or_else(|| {
            AuthenticationError::new(
                AuthenticationErrorCode::OauthStateInvalid,
                "Missing OAuth state in callback",
                false,
            )
        })?;

        let pending = {
            let mut guard = self.pending.write().map_err(|_| {
                AuthenticationError::new(
                    AuthenticationErrorCode::CredentialStorageError,
                    "OAuth pending state lock poisoned",
                    false,
                )
            })?;
            guard.remove(state)
        }
        .ok_or_else(|| {
            AuthenticationError::new(
                AuthenticationErrorCode::OauthStateInvalid,
                "OAuth state mismatch or already consumed",
                false,
            )
        })?;

        if let Some(err) = callback.error {
            if err == "access_denied" {
                return Err(AuthenticationError::new(
                    AuthenticationErrorCode::OauthCancelled,
                    "User cancelled OAuth authorization",
                    false,
                ));
            }
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::OauthProviderError,
                format!(
                    "OAuth provider error '{err}': {}",
                    callback.error_description.unwrap_or_default()
                ),
                false,
            ));
        }

        let code = callback.code.ok_or_else(|| {
            AuthenticationError::new(
                AuthenticationErrorCode::OauthProviderError,
                "Missing authorization code in OAuth callback",
                false,
            )
        })?;

        let mut params = HashMap::new();
        params.insert("grant_type".into(), "authorization_code".into());
        params.insert("code".into(), code);
        params.insert("client_id".into(), pending.config.client_id);
        params.insert("redirect_uri".into(), pending.config.redirect_uri);
        if let Some(verifier) = pending.pkce_verifier {
            params.insert("code_verifier".into(), verifier);
        }

        self.transport
            .post_form(&pending.config.token_url, &params)
            .await
    }

    /// Refreshes an OAuth2 token using a refresh_token.
    pub async fn refresh_token(
        &self,
        config: &OAuth2Configuration,
        refresh_token: &str,
    ) -> Result<OAuthTokenResponse, AuthenticationError> {
        let mut params = HashMap::new();
        params.insert("grant_type".into(), "refresh_token".into());
        params.insert("refresh_token".into(), refresh_token.to_string());
        params.insert("client_id".into(), config.client_id.clone());

        self.transport
            .post_form(&config.token_url, &params)
            .await
            .map_err(|e| {
                AuthenticationError::new(
                    AuthenticationErrorCode::TokenRefreshFailed,
                    e.message,
                    e.retryable,
                )
            })
    }

    /// Revokes an OAuth2 token remotely if a revocation URL is provided.
    pub async fn revoke_token(
        &self,
        revocation_url: &str,
        token: &str,
    ) -> Result<(), AuthenticationError> {
        self.transport.revoke(revocation_url, token).await
    }
}
