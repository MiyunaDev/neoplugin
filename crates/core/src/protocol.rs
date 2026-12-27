//! Protocol envelopes, events, normalized extension errors, and API version validation
//! per ADR-004 and ADR-006.

use crate::UeeError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use thiserror::Error;

/// Current Universal Extension Engine protocol and Extension API version.
pub const PROTOCOL_VERSION: &str = "1.0";

/// Supported major version for `apiVersion` compatibility checks.
const SUPPORTED_API_MAJOR: u64 = 1;

fn default_protocol_version() -> String {
    PROTOCOL_VERSION.to_string()
}

/// Versioned request envelope for cross-runtime extension calls (ADR-004 / ADR-006).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolEnvelope {
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    pub request_id: String,
    pub extension_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl ProtocolEnvelope {
    /// Creates a new protocol envelope with the current `PROTOCOL_VERSION`.
    pub fn new(
        request_id: impl Into<String>,
        extension_id: impl Into<String>,
        method: impl Into<String>,
        params: Value,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            extension_id: extension_id.into(),
            source_id: None,
            source_instance_id: None,
            method: method.into(),
            params,
        }
    }
}

/// Versioned response envelope returned by runtime adapters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolResponse {
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    pub request_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ExtensionError>,
}

impl ProtocolResponse {
    /// Constructs a successful protocol response.
    pub fn success(request_id: impl Into<String>, result: Value) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Constructs a failed protocol response with a normalized `ExtensionError`.
    pub fn failure(request_id: impl Into<String>, error: ExtensionError) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

/// Structured progress, status, and warning events emitted during extension execution (ADR-006 §14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ExtensionEvent {
    #[serde(rename_all = "camelCase")]
    Progress {
        request_id: String,
        current: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Status {
        request_id: String,
        status: String,
    },
    #[serde(rename_all = "camelCase")]
    Warning {
        request_id: String,
        message: String,
    },
}

impl ExtensionEvent {
    /// Returns the `request_id` associated with this event.
    pub fn request_id(&self) -> &str {
        match self {
            ExtensionEvent::Progress { request_id, .. }
            | ExtensionEvent::Status { request_id, .. }
            | ExtensionEvent::Warning { request_id, .. } => request_id,
        }
    }
}

/// Normalized error categories across all extension runtimes (ADR-006 §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionErrorCategory {
    Network,
    Authentication,
    Permission,
    NotFound,
    Parsing,
    Runtime,
    Timeout,
    Cancelled,
    Unsupported,
    Unknown,
}

/// Normalized error structure returned by extensions and runtime adapters (ADR-006 §13).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Error)]
#[error("[{code}] {message}")]
#[serde(rename_all = "camelCase")]
pub struct ExtensionError {
    pub code: String,
    pub message: String,
    pub category: ExtensionErrorCategory,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<HashMap<String, Value>>,
}

impl ExtensionError {
    /// Creates a new `ExtensionError`.
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        category: ExtensionErrorCategory,
        retryable: bool,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            category,
            retryable,
            details: None,
        }
    }

    /// Attaches structured error details.
    pub fn with_details(mut self, details: HashMap<String, Value>) -> Self {
        self.details = Some(details);
        self
    }
}

impl From<&UeeError> for ExtensionError {
    fn from(err: &UeeError) -> Self {
        match err {
            UeeError::Validation(msg) => Self::new(
                "PARSE_ERROR",
                msg.clone(),
                ExtensionErrorCategory::Parsing,
                false,
            ),
            UeeError::Security(msg) | UeeError::PermissionDenied(msg) => Self::new(
                "ACCESS_DENIED",
                msg.clone(),
                ExtensionErrorCategory::Permission,
                false,
            ),
            UeeError::Integrity(msg) => Self::new(
                "INTEGRITY_ERROR",
                msg.clone(),
                ExtensionErrorCategory::Runtime,
                false,
            ),
            UeeError::QuotaExceeded(msg) => Self::new(
                "QUOTA_EXCEEDED",
                msg.clone(),
                ExtensionErrorCategory::Permission,
                true,
            ),
            UeeError::CapabilityUnsupported(msg) => Self::new(
                "UNSUPPORTED",
                msg.clone(),
                ExtensionErrorCategory::Unsupported,
                false,
            ),
            UeeError::Timeout(msg) => Self::new(
                "TIMEOUT",
                msg.clone(),
                ExtensionErrorCategory::Timeout,
                true,
            ),
            UeeError::InvalidStateTransition { .. } | UeeError::Internal(_) => Self::new(
                "RUNTIME_ERROR",
                err.to_string(),
                ExtensionErrorCategory::Runtime,
                false,
            ),
            UeeError::NotFound(msg) => Self::new(
                "CONTENT_NOT_FOUND",
                msg.clone(),
                ExtensionErrorCategory::NotFound,
                false,
            ),
        }
    }
}

/// Validates an Extension API version string (ADR-006 §17).
///
/// Accepts `"<major>.<minor>"` (e.g. `"1.0"`) and `"<major>.<minor>.<patch>"` (e.g. `"1.0.0"`).
/// Only major version `1` is compatible with the current engine.
pub fn validate_api_version(version: &str) -> Result<(), UeeError> {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return Err(UeeError::Validation(
            "apiVersion cannot be empty".to_string(),
        ));
    }

    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err(UeeError::Validation(format!(
            "Invalid apiVersion '{version}': expected '<major>.<minor>' or '<major>.<minor>.<patch>'"
        )));
    }

    let mut nums = Vec::with_capacity(parts.len());
    for part in &parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(UeeError::Validation(format!(
                "Invalid apiVersion '{version}': non-numeric version component '{part}'"
            )));
        }
        let n = part.parse::<u64>().map_err(|_| {
            UeeError::Validation(format!("Invalid apiVersion '{version}': integer overflow"))
        })?;
        nums.push(n);
    }

    let major = nums[0];
    if major != SUPPORTED_API_MAJOR {
        return Err(UeeError::Validation(format!(
            "Incompatible apiVersion '{version}': major version {major} is not supported (expected {SUPPORTED_API_MAJOR}.x)"
        )));
    }

    Ok(())
}
