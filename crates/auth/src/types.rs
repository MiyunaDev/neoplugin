//! Core authentication models, states, inputs, and events (ADR-009 Sections 4, 5, 6, 15).

use crate::cookies::Cookie;
use crate::error::AuthenticationError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Supported authentication methods (ADR-009 Section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthenticationMethod {
    None,
    UsernamePassword,
    Cookie,
    BearerToken,
    ApiKey,
    OAuth2,
    Custom,
}

impl AuthenticationMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthenticationMethod::None => "none",
            AuthenticationMethod::UsernamePassword => "username_password",
            AuthenticationMethod::Cookie => "cookie",
            AuthenticationMethod::BearerToken => "bearer_token",
            AuthenticationMethod::ApiKey => "api_key",
            AuthenticationMethod::OAuth2 => "oauth2",
            AuthenticationMethod::Custom => "custom",
        }
    }

    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "none" => Some(AuthenticationMethod::None),
            "username_password" => Some(AuthenticationMethod::UsernamePassword),
            "cookie" => Some(AuthenticationMethod::Cookie),
            "bearer_token" => Some(AuthenticationMethod::BearerToken),
            "api_key" => Some(AuthenticationMethod::ApiKey),
            "oauth2" => Some(AuthenticationMethod::OAuth2),
            "custom" => Some(AuthenticationMethod::Custom),
            _ => None,
        }
    }
}

/// Lifecycle states of an authentication session/account (ADR-009 Section 6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthenticationState {
    Unauthenticated,
    Pending,
    Authenticated,
    Expired,
    Refreshing,
    Revoked,
    Error,
}

impl AuthenticationState {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthenticationState::Unauthenticated => "unauthenticated",
            AuthenticationState::Pending => "pending",
            AuthenticationState::Authenticated => "authenticated",
            AuthenticationState::Expired => "expired",
            AuthenticationState::Refreshing => "refreshing",
            AuthenticationState::Revoked => "revoked",
            AuthenticationState::Error => "error",
        }
    }

    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "unauthenticated" => Some(AuthenticationState::Unauthenticated),
            "pending" => Some(AuthenticationState::Pending),
            "authenticated" => Some(AuthenticationState::Authenticated),
            "expired" => Some(AuthenticationState::Expired),
            "refreshing" => Some(AuthenticationState::Refreshing),
            "revoked" => Some(AuthenticationState::Revoked),
            "error" => Some(AuthenticationState::Error),
            _ => None,
        }
    }
}

/// Extension-declared authentication metadata (never contains credentials).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationMetadata {
    pub supported_methods: Vec<AuthenticationMethod>,
    pub required: bool,
    #[serde(default)]
    pub multi_account: bool,
    pub login_url: Option<String>,
}

/// Result returned by authentication operations (never contains raw secrets).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationResult {
    pub state: AuthenticationState,
    pub account_id: Option<String>,
    pub authenticated_at: Option<String>,
    pub expires_at: Option<String>,
    pub error: Option<AuthenticationError>,
}

/// Input provided during login/add_account. Custom `Debug` redacts all secret fields.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum AuthenticationInput {
    None,
    UsernamePassword {
        username: String,
        password: String,
    },
    Cookie {
        url: String,
        cookies: Vec<Cookie>,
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
        payload: serde_json::Value,
    },
}

impl AuthenticationInput {
    pub fn method(&self) -> AuthenticationMethod {
        match self {
            AuthenticationInput::None => AuthenticationMethod::None,
            AuthenticationInput::UsernamePassword { .. } => AuthenticationMethod::UsernamePassword,
            AuthenticationInput::Cookie { .. } => AuthenticationMethod::Cookie,
            AuthenticationInput::BearerToken { .. } => AuthenticationMethod::BearerToken,
            AuthenticationInput::ApiKey { .. } => AuthenticationMethod::ApiKey,
            AuthenticationInput::OAuth2 { .. } => AuthenticationMethod::OAuth2,
            AuthenticationInput::Custom { .. } => AuthenticationMethod::Custom,
        }
    }
}

impl fmt::Debug for AuthenticationInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthenticationInput::None => write!(f, "AuthenticationInput::None"),
            AuthenticationInput::UsernamePassword { username, .. } => f
                .debug_struct("UsernamePassword")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
            AuthenticationInput::Cookie { url, cookies } => f
                .debug_struct("Cookie")
                .field("url", url)
                .field("cookie_count", &cookies.len())
                .finish(),
            AuthenticationInput::BearerToken { expires_at, .. } => f
                .debug_struct("BearerToken")
                .field("token", &"[REDACTED]")
                .field("expires_at", expires_at)
                .finish(),
            AuthenticationInput::ApiKey { header_name, .. } => f
                .debug_struct("ApiKey")
                .field("key", &"[REDACTED]")
                .field("header_name", header_name)
                .finish(),
            AuthenticationInput::OAuth2 { expires_at, .. } => f
                .debug_struct("OAuth2")
                .field("access_token", &"[REDACTED]")
                .field("refresh_token", &"[REDACTED]")
                .field("expires_at", expires_at)
                .finish(),
            AuthenticationInput::Custom { .. } => write!(f, "AuthenticationInput::Custom([REDACTED])"),
        }
    }
}

/// Authentication lifecycle events emitted via `tokio::sync::broadcast` (never contain credentials).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthenticationEvent {
    LoginStarted {
        account_id: Option<String>,
    },
    LoginCompleted {
        account_id: String,
    },
    LoginFailed {
        error: AuthenticationError,
    },
    SessionExpired {
        account_id: String,
    },
    TokenRefreshed {
        account_id: String,
    },
    LogoutCompleted {
        account_id: String,
    },
}
