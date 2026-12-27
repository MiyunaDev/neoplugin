//! Normalized authentication errors with secret redaction (ADR-009 Section 16).

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uee_core::UeeError;

/// Normalized error codes defined by ADR-009 Section 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AuthenticationErrorCode {
    AuthRequired,
    InvalidCredentials,
    SessionExpired,
    TokenExpired,
    TokenRefreshFailed,
    OauthCancelled,
    OauthStateInvalid,
    OauthProviderError,
    CredentialStorageError,
    SessionRevoked,
    Unsupported,
}

/// Normalized authentication error returned to callers and extensions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[error("{code:?}: {message}")]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationError {
    pub code: AuthenticationErrorCode,
    pub message: String,
    pub retryable: bool,
}

impl AuthenticationError {
    pub fn new(
        code: AuthenticationErrorCode,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            code,
            message: sanitize_error_message(&message.into()),
            retryable,
        }
    }

    pub fn into_uee_error(self) -> UeeError {
        match self.code {
            AuthenticationErrorCode::Unsupported => UeeError::CapabilityUnsupported(self.message),
            AuthenticationErrorCode::AuthRequired
            | AuthenticationErrorCode::InvalidCredentials
            | AuthenticationErrorCode::SessionRevoked => UeeError::PermissionDenied(self.message),
            AuthenticationErrorCode::OauthStateInvalid => UeeError::Security(self.message),
            _ => UeeError::Internal(self.message),
        }
    }
}

/// Strips common secret patterns from server error messages before surfacing them.
pub fn sanitize_error_message(raw: &str) -> String {
    let mut sanitized = raw.to_string();
    for marker in ["Bearer ", "bearer ", "token=", "password=", "secret=", "api_key="] {
        if let Some(idx) = sanitized.find(marker) {
            let prefix_end = idx + marker.len();
            let rest = &sanitized[prefix_end..];
            let token_len = rest
                .find(|c: char| c.is_whitespace() || c == '&' || c == ';' || c == '"')
                .unwrap_or(rest.len());
            sanitized.replace_range(prefix_end..prefix_end + token_len, "[REDACTED]");
        }
    }
    sanitized
}
