//! Normalized network error model for ADR-017 (Section 18).

use serde::{Deserialize, Serialize};
use uee_core::UeeError;

/// Standardized error codes defined in ADR-017 Section 18.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NetworkErrorCode {
    NetworkOffline,
    NetworkTimeout,
    NetworkDnsFailed,
    NetworkTlsFailed,
    NetworkConnectionFailed,
    NetworkRedirectBlocked,
    NetworkPermissionDenied,
    NetworkDomainBlocked,
    NetworkDestinationBlocked,
    NetworkProxyFailed,
    NetworkRateLimited,
    NetworkResponseTooLarge,
    NetworkCancelled,
    NetworkInvalidResponse,
}

impl NetworkErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NetworkOffline => "NETWORK_OFFLINE",
            Self::NetworkTimeout => "NETWORK_TIMEOUT",
            Self::NetworkDnsFailed => "NETWORK_DNS_FAILED",
            Self::NetworkTlsFailed => "NETWORK_TLS_FAILED",
            Self::NetworkConnectionFailed => "NETWORK_CONNECTION_FAILED",
            Self::NetworkRedirectBlocked => "NETWORK_REDIRECT_BLOCKED",
            Self::NetworkPermissionDenied => "NETWORK_PERMISSION_DENIED",
            Self::NetworkDomainBlocked => "NETWORK_DOMAIN_BLOCKED",
            Self::NetworkDestinationBlocked => "NETWORK_DESTINATION_BLOCKED",
            Self::NetworkProxyFailed => "NETWORK_PROXY_FAILED",
            Self::NetworkRateLimited => "NETWORK_RATE_LIMITED",
            Self::NetworkResponseTooLarge => "NETWORK_RESPONSE_TOO_LARGE",
            Self::NetworkCancelled => "NETWORK_CANCELLED",
            Self::NetworkInvalidResponse => "NETWORK_INVALID_RESPONSE",
        }
    }
}

/// Structured, credential-safe network error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkError {
    pub code: NetworkErrorCode,
    pub message: String,
    pub retryable: bool,
    pub retry_after_ms: Option<u64>,
}

impl std::fmt::Display for NetworkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for NetworkError {}

impl NetworkError {
    pub fn new(code: NetworkErrorCode, message: impl Into<String>) -> Self {
        let retryable = matches!(
            code,
            NetworkErrorCode::NetworkTimeout
                | NetworkErrorCode::NetworkConnectionFailed
                | NetworkErrorCode::NetworkRateLimited
        );
        Self {
            code,
            message: redact_sensitive_text(&message.into()),
            retryable,
            retry_after_ms: None,
        }
    }

    pub fn with_retry_after(mut self, retry_after_ms: u64) -> Self {
        self.retry_after_ms = Some(retry_after_ms);
        self
    }

    pub fn non_retryable(mut self) -> Self {
        self.retryable = false;
        self
    }
}

impl From<NetworkError> for UeeError {
    fn from(err: NetworkError) -> Self {
        match err.code {
            NetworkErrorCode::NetworkTimeout => UeeError::Timeout(err.message),
            NetworkErrorCode::NetworkPermissionDenied | NetworkErrorCode::NetworkDomainBlocked => {
                UeeError::PermissionDenied(err.message)
            }
            NetworkErrorCode::NetworkDestinationBlocked
            | NetworkErrorCode::NetworkRedirectBlocked
            | NetworkErrorCode::NetworkTlsFailed => UeeError::Security(err.message),
            NetworkErrorCode::NetworkResponseTooLarge | NetworkErrorCode::NetworkRateLimited => {
                UeeError::QuotaExceeded(err.message)
            }
            NetworkErrorCode::NetworkInvalidResponse => UeeError::Validation(err.message),
            NetworkErrorCode::NetworkOffline
            | NetworkErrorCode::NetworkDnsFailed
            | NetworkErrorCode::NetworkConnectionFailed
            | NetworkErrorCode::NetworkProxyFailed
            | NetworkErrorCode::NetworkCancelled => UeeError::Internal(format!(
                "{}: {}",
                err.code.as_str(),
                err.message
            )),
        }
    }
}

/// Redacts common credential patterns from error messages so secrets never leak.
pub fn redact_sensitive_text(input: &str) -> String {
    let mut out = input.to_string();
    // Redact userinfo in URLs like http://user:pass@host
    if let Some(scheme_idx) = out.find("://") {
        let after_scheme = scheme_idx + 3;
        if let Some(at_rel) = out[after_scheme..].find('@') {
            let slash_rel = out[after_scheme..].find('/').unwrap_or(usize::MAX);
            if at_rel < slash_rel {
                out.replace_range(after_scheme..after_scheme + at_rel, "[REDACTED]");
            }
        }
    }
    out
}
