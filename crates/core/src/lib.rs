//! Domain-neutral core types, manifest parser, lifecycle state machine, and errors for UEE.

pub mod logging;
pub mod observability;
pub mod protocol;

pub use logging::*;
pub use observability::*;
pub use protocol::*;

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use thiserror::Error;

/// JSON-RPC 2.0 and Miyuna Capability Broker error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum BrokerErrorCode {
    ParseError = -32700,
    InvalidRequest = -32600,
    MethodNotFound = -32601,
    InvalidParams = -32602,
    InternalError = -32603,
    PermissionDenied = -32001,
    QuotaExceeded = -32002,
    CapabilityUnsupported = -32003,
    CapabilityTimeout = -32004,
    CapabilityProviderError = -32005,
    RateLimitExceeded = -32006,
}

impl BrokerErrorCode {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Core error type for the Universal Extension Engine.
#[derive(Debug, Error)]
pub enum UeeError {
    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Security violation: {0}")]
    Security(String),

    #[error("Integrity check failed: {0}")]
    Integrity(String),

    #[error("Permission denied: {0}")]
    PermissionDenied(String),

    #[error("Quota exceeded: {0}")]
    QuotaExceeded(String),

    #[error("Capability unsupported: {0}")]
    CapabilityUnsupported(String),

    #[error("Timeout: {0}")]
    Timeout(String),

    #[error("Invalid state transition from {from:?} to {to:?}")]
    InvalidStateTransition { from: PluginState, to: PluginState },

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Internal error: {0}")]
    Internal(String),
}

impl UeeError {
    pub fn to_broker_code(&self) -> BrokerErrorCode {
        match self {
            UeeError::Validation(_) => BrokerErrorCode::InvalidParams,
            UeeError::Security(_) | UeeError::PermissionDenied(_) => {
                BrokerErrorCode::PermissionDenied
            }
            UeeError::QuotaExceeded(_) => BrokerErrorCode::QuotaExceeded,
            UeeError::CapabilityUnsupported(_) => BrokerErrorCode::CapabilityUnsupported,
            UeeError::Timeout(_) => BrokerErrorCode::CapabilityTimeout,
            UeeError::Integrity(_)
            | UeeError::InvalidStateTransition { .. }
            | UeeError::NotFound(_)
            | UeeError::Internal(_) => BrokerErrorCode::InternalError,
        }
    }
}

/// Plugin lifecycle state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PluginState {
    Installed,
    Inactive,
    Activating,
    Active,
    Deactivating,
    Error,
}

impl PluginState {
    pub fn can_transition_to(self, next: PluginState) -> bool {
        matches!(
            (self, next),
            (PluginState::Installed, PluginState::Inactive)
                | (PluginState::Installed, PluginState::Activating)
                | (PluginState::Inactive, PluginState::Activating)
                | (PluginState::Activating, PluginState::Active)
                | (PluginState::Activating, PluginState::Error)
                | (PluginState::Active, PluginState::Deactivating)
                | (PluginState::Active, PluginState::Error)
                | (PluginState::Deactivating, PluginState::Inactive)
                | (PluginState::Deactivating, PluginState::Error)
                | (PluginState::Error, PluginState::Inactive)
                | (PluginState::Error, PluginState::Activating)
        )
    }

    pub fn transition(self, next: PluginState) -> Result<PluginState, UeeError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(UeeError::InvalidStateTransition {
                from: self,
                to: next,
            })
        }
    }
}

/// Supported artifact types (Tripartite Layer 1: Artifact).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactType {
    WebBundle,
    QuickjsModule,
    WasmModule,
    ThemeBundle,
    ServiceConnector,
    DeclarativeWorkflow,
    NativeAdapter,
    JvmModule,
}

/// Supported contribution types (Tripartite Layer 2: Contribution).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContributionType {
    Route,
    Widget,
    MenuEntry,
    Theme,
    BackgroundWorker,
    CommandHandler,
    SourceProvider,
    EventListener,
    CapabilityProvider,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeTarget {
    BrowserSandbox,
    Quickjs,
    Wasmtime,
    Jvm,
    Declarative,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentTarget {
    SandboxedClient,
    EmbeddedFfi,
    StandaloneDaemon,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAuthor {
    pub name: String,
    pub email: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEngines {
    pub miyuna: String,
    #[serde(default)]
    pub client: Option<HashMap<String, serde_json::Value>>,
    #[serde(default)]
    pub runtime: Option<Vec<RuntimeTarget>>,
    #[serde(default)]
    pub deployment: Option<Vec<DeploymentTarget>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginArtifact {
    #[serde(rename = "type")]
    pub artifact_type: ArtifactType,
    pub entry: String,
    pub integrity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerType {
    QuickjsModule,
    WasmModule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWorker {
    #[serde(rename = "type")]
    pub worker_type: WorkerType,
    pub entry: String,
    pub integrity: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contribution {
    #[serde(rename = "type")]
    pub contribution_type: ContributionType,
    pub id: String,
    pub title: String,
    pub path: Option<String>,
    pub icon: Option<String>,
    pub slot: Option<String>,
    pub events: Option<Vec<String>>,
    pub provides_capability: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDeclaration {
    pub name: String,
    pub reason: Option<String>,
    pub quota: Option<String>,
    pub domains: Option<Vec<String>>,
    pub operations: Option<Vec<String>>,
}

/// Canonical Miyuna Universal Plugin Manifest (`plugin.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    pub description: Option<String>,
    pub author: Option<PluginAuthor>,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub icon: Option<String>,
    pub engines: PluginEngines,
    pub artifact: PluginArtifact,
    pub worker: Option<PluginWorker>,
    #[serde(default)]
    pub contributions: Vec<Contribution>,
    #[serde(default)]
    pub capabilities: Vec<CapabilityDeclaration>,
    #[serde(default)]
    pub dependencies: HashMap<String, String>,
}

impl PluginManifest {
    pub fn parse_json(json_str: &str) -> Result<Self, UeeError> {
        let manifest: Self = serde_json::from_str(json_str)
            .map_err(|e| UeeError::Validation(format!("Invalid plugin.json: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), UeeError> {
        if !is_valid_plugin_id(&self.id) {
            return Err(UeeError::Validation(format!(
                "Invalid reverse-domain plugin ID: '{}'",
                self.id
            )));
        }
        if self.name.len() < 2 || self.name.len() > 64 {
            return Err(UeeError::Validation(format!(
                "Plugin name '{}' must be between 2 and 64 characters",
                self.name
            )));
        }
        if !is_valid_semver(&self.version) {
            return Err(UeeError::Validation(format!(
                "Invalid SemVer 2.0.0 version: '{}'",
                self.version
            )));
        }
        if let Some(api_version) = &self.api_version {
            validate_api_version(api_version)?;
        }
        if !is_safe_relative_path(&self.artifact.entry) {
            return Err(UeeError::Security(format!(
                "Unsafe artifact entry path: '{}'",
                self.artifact.entry
            )));
        }
        if let Some(worker) = &self.worker {
            if !is_safe_relative_path(&worker.entry) {
                return Err(UeeError::Security(format!(
                    "Unsafe worker entry path: '{}'",
                    worker.entry
                )));
            }
        }
        if let Some(icon) = &self.icon {
            if !is_safe_relative_path(icon) {
                return Err(UeeError::Security(format!("Unsafe icon path: '{icon}'")));
            }
        }
        Ok(())
    }
}

pub fn is_valid_plugin_id(id: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-z0-9]+(\.[a-z0-9_-]+)+$").unwrap());
    re.is_match(id)
}

fn sanitize_id_segment(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        let mapped = if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            prev_dash = false;
            lower
        } else if !prev_dash && !out.is_empty() {
            prev_dash = true;
            '-'
        } else {
            continue;
        };
        if out.len() >= max_len {
            break;
        }
        out.push(mapped);
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Normalizes a raw source or plugin identifier into a valid reverse-domain UEE plugin ID.
///
/// Returns `raw_id` unchanged if it already satisfies [`is_valid_plugin_id`] within 128 bytes.
/// Otherwise sanitizes `namespace` (defaulting to `"uee"`) and `raw_id` into `org.<ns>.<slug>`.
pub fn normalize_plugin_id(namespace: Option<&str>, raw_id: &str) -> String {
    if is_valid_plugin_id(raw_id) && raw_id.len() <= 128 {
        return raw_id.to_string();
    }
    let ns = sanitize_id_segment(namespace.unwrap_or("uee"), "uee", 48);
    let prefix = format!("org.{ns}.");
    let max_slug_len = 128usize.saturating_sub(prefix.len()).max(1);
    let slug = sanitize_id_segment(raw_id, "ext", max_slug_len);
    format!("{prefix}{slug}")
}

pub fn is_valid_semver(version: &str) -> bool {
    semver::Version::parse(version).is_ok()
}

pub fn is_safe_relative_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    if trimmed.contains("..") {
        return false;
    }
    // Reject Windows drive letters like C:\foo
    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quickjs_and_theme_manifests() {
        let json = r#"{
            "$schema": "https://specs.miyunadev.org/schemas/v1/plugin.schema.json",
            "id": "org.miyunadev.theme-midnight",
            "name": "Midnight Theme",
            "version": "1.0.0",
            "engines": {
                "miyuna": ">=1.0.0 <2.0.0",
                "runtime": ["declarative"],
                "deployment": ["sandboxed-client", "standalone-daemon"]
            },
            "artifact": {
                "type": "theme-bundle",
                "entry": "tokens.json"
            },
            "contributions": [
                { "type": "theme", "id": "midnight", "title": "Midnight" }
            ],
            "capabilities": [
                { "name": "theme.tokens" }
            ]
        }"#;

        let m = PluginManifest::parse_json(json).expect("should parse valid manifest");
        assert_eq!(m.artifact.artifact_type, ArtifactType::ThemeBundle);
        assert_eq!(m.contributions[0].contribution_type, ContributionType::Theme);
    }

    #[test]
    fn rejects_zip_slip_entry() {
        let json = r#"{
            "id": "org.miyunadev.evil",
            "name": "Evil Plugin",
            "version": "1.0.0",
            "engines": { "miyuna": ">=1.0.0" },
            "artifact": { "type": "quickjs-module", "entry": "../../evil.js" }
        }"#;
        let err = PluginManifest::parse_json(json).unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));
    }

    #[test]
    fn lifecycle_state_transitions() {
        let s = PluginState::Installed;
        let s = s.transition(PluginState::Inactive).unwrap();
        let s = s.transition(PluginState::Activating).unwrap();
        let s = s.transition(PluginState::Active).unwrap();
        assert!(s.transition(PluginState::Installed).is_err());
    }

    #[test]
    fn validates_api_versions() {
        assert!(validate_api_version("1.0").is_ok());
        assert!(validate_api_version("1.0.0").is_ok());
        assert!(validate_api_version("1.1").is_ok());
        assert!(validate_api_version(" 1.2.3 ").is_ok());

        assert!(validate_api_version("2.0").is_err());
        assert!(validate_api_version("0.9").is_err());
        assert!(validate_api_version("").is_err());
        assert!(validate_api_version("1").is_err());
        assert!(validate_api_version("1.0.0.0").is_err());
        assert!(validate_api_version("1.a").is_err());
        assert!(validate_api_version("-1.0").is_err());
    }

    #[test]
    fn manifest_validates_api_version_when_present() {
        let valid = r#"{
            "id": "org.miyunadev.source-example",
            "name": "Example Source",
            "version": "1.0.0",
            "apiVersion": "1.0",
            "engines": { "miyuna": ">=1.0.0" },
            "artifact": { "type": "quickjs-module", "entry": "index.js" }
        }"#;
        let parsed = PluginManifest::parse_json(valid).expect("valid apiVersion should parse");
        assert_eq!(parsed.api_version.as_deref(), Some("1.0"));

        let invalid = valid.replace("\"1.0\"", "\"2.0\"");
        let err = PluginManifest::parse_json(&invalid).unwrap_err();
        assert!(matches!(err, UeeError::Validation(_)));
    }

    #[test]
    fn protocol_envelope_response_and_events_roundtrip() {
        let env = ProtocolEnvelope::new(
            "req-1",
            "com.example.manga",
            "search",
            serde_json::json!({ "query": "naruto", "page": 1 }),
        );
        assert_eq!(env.protocol_version, PROTOCOL_VERSION);
        let json = serde_json::to_string(&env).unwrap();
        let decoded: ProtocolEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, env);

        let err = ExtensionError::new(
            "NETWORK_ERROR",
            "upstream 503",
            ExtensionErrorCategory::Network,
            true,
        );
        let resp = ProtocolResponse::failure("req-1", err);
        assert!(!resp.ok);
        let resp_json = serde_json::to_string(&resp).unwrap();
        let resp_decoded: ProtocolResponse = serde_json::from_str(&resp_json).unwrap();
        assert_eq!(resp_decoded, resp);

        let evt = ExtensionEvent::Progress {
            request_id: "req-1".into(),
            current: 3,
            total: Some(10),
            message: Some("Downloading pages".into()),
        };
        assert_eq!(evt.request_id(), "req-1");
        let evt_json = serde_json::to_string(&evt).unwrap();
        assert!(evt_json.contains("\"type\":\"progress\""));
        let evt_decoded: ExtensionEvent = serde_json::from_str(&evt_json).unwrap();
        assert_eq!(evt_decoded, evt);
    }

    #[test]
    fn extension_error_from_uee_error() {
        let timeout = UeeError::Timeout("exceeded 5s".into());
        let ext_err = ExtensionError::from(&timeout);
        assert_eq!(ext_err.code, "TIMEOUT");
        assert_eq!(ext_err.category, ExtensionErrorCategory::Timeout);
        assert!(ext_err.retryable);
    }

    #[test]
    fn extension_logger_redacts_secrets_and_enforces_ring_buffer() {
        use std::sync::Arc;
        let buffer = Arc::new(LogBuffer::new(2));
        let logger = ExtensionLogger::new("com.example.source", Arc::clone(&buffer))
            .with_request_id("req-42");

        logger.debug("first", None);
        logger.info(
            "login attempt",
            Some(serde_json::json!({
                "username": "alice",
                "password": "super-secret-password",
                "nested": {
                    "apiKey": "key-123",
                    "safeField": "ok"
                }
            })),
        );
        logger.warn("third", None);

        let entries = buffer.entries("com.example.source");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].message, "login attempt");
        assert_eq!(entries[0].request_id.as_deref(), Some("req-42"));
        let data = entries[0].data.as_ref().unwrap();
        assert_eq!(data["username"], "alice");
        assert_eq!(data["password"], "[REDACTED]");
        assert_eq!(data["nested"]["apiKey"], "[REDACTED]");
        assert_eq!(data["nested"]["safeField"], "ok");
        assert_eq!(entries[1].message, "third");

        let warns = buffer.entries_by_level("com.example.source", LogLevel::Warn);
        assert_eq!(warns.len(), 1);
        assert_eq!(warns[0].level, LogLevel::Warn);
    }

    #[test]
    fn normalizes_plugin_ids_to_valid_reverse_domain() {
        assert_eq!(
            normalize_plugin_id(Some("lnreader"), "meionovel"),
            "org.lnreader.meionovel"
        );
        assert_eq!(normalize_plugin_id(None, "WTR_LAB"), "org.uee.wtr-lab");
        assert_eq!(
            normalize_plugin_id(Some("lnreader"), "org.lnreader.already-valid"),
            "org.lnreader.already-valid"
        );

        let empty = normalize_plugin_id(None, "---");
        assert_eq!(empty, "org.uee.ext");
        assert!(is_valid_plugin_id(&empty));

        let long_raw = "a".repeat(200);
        let long_norm = normalize_plugin_id(Some("lnreader"), &long_raw);
        assert!(long_norm.len() <= 128);
        assert!(is_valid_plugin_id(&long_norm));
    }
}
