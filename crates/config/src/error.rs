//! Normalized configuration error model (ADR-019 Section 14).

use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Normalized error codes shared across all UEE runtimes (ADR-019 Section 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfigErrorCode {
    ConfigNotFound,
    ConfigInvalidSchema,
    ConfigValidationFailed,
    ConfigPermissionDenied,
    ConfigScopeMismatch,
    ConfigConflict,
    ConfigMigrationFailed,
    ConfigSecretUnavailable,
    ConfigReloadRequired,
    ConfigImmutable,
}

impl ConfigErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigNotFound => "CONFIG_NOT_FOUND",
            Self::ConfigInvalidSchema => "CONFIG_INVALID_SCHEMA",
            Self::ConfigValidationFailed => "CONFIG_VALIDATION_FAILED",
            Self::ConfigPermissionDenied => "CONFIG_PERMISSION_DENIED",
            Self::ConfigScopeMismatch => "CONFIG_SCOPE_MISMATCH",
            Self::ConfigConflict => "CONFIG_CONFLICT",
            Self::ConfigMigrationFailed => "CONFIG_MIGRATION_FAILED",
            Self::ConfigSecretUnavailable => "CONFIG_SECRET_UNAVAILABLE",
            Self::ConfigReloadRequired => "CONFIG_RELOAD_REQUIRED",
            Self::ConfigImmutable => "CONFIG_IMMUTABLE",
        }
    }
}

impl fmt::Display for ConfigErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured configuration error that never exposes secret values.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[error("{code}: {message}")]
pub struct ConfigError {
    pub code: ConfigErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl ConfigError {
    pub fn new(code: ConfigErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: None,
        }
    }

    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigNotFound, msg)
    }

    pub fn invalid_schema(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigInvalidSchema, msg)
    }

    pub fn validation_failed(field: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigValidationFailed, msg).with_field(field)
    }

    pub fn permission_denied(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigPermissionDenied, msg)
    }

    pub fn scope_mismatch(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigScopeMismatch, msg)
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigConflict, msg)
    }

    pub fn migration_failed(msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigMigrationFailed, msg)
    }

    pub fn secret_unavailable(field: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigSecretUnavailable, msg).with_field(field)
    }

    pub fn reload_required(field: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigReloadRequired, msg).with_field(field)
    }

    pub fn immutable(field: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(ConfigErrorCode::ConfigImmutable, msg).with_field(field)
    }
}
