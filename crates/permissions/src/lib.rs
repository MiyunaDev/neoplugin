//! Capability grant store, policy enforcement, domain whitelisting, trust levels,
//! security audit logging, anomaly tracking, and quota parsing (ADR-007).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use uee_core::{PluginManifest, UeeError};

static AUDIT_SEQ: AtomicU64 = AtomicU64::new(1);

const SENSITIVE_KEY_PATTERNS: &[&str] = &[
    "password",
    "token",
    "secret",
    "cookie",
    "authorization",
    "api_key",
    "apikey",
    "credential",
];

/// Lifecycle state of a capability permission (ADR-007 Section 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionStatus {
    Granted,
    Denied,
    Prompt,
    Declared,
    Pending,
    Revoked,
    Restricted,
}

/// Scope at which a permission grant applies (ADR-007 Section 6).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionScope {
    #[default]
    Extension,
    Source(String),
    SourceInstance(String),
    Session(String),
    Request(String),
}

/// Request payload when an extension asks for capabilities (ADR-007 Section 5.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub extension_id: String,
    pub permissions: Vec<String>,
    pub reason: Option<String>,
    pub required: bool,
}

/// Constraints attached to a capability grant.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PermissionConstraints {
    pub quota_bytes: Option<u64>,
    pub allowed_domains: Option<Vec<String>>,
    pub allowed_operations: Option<Vec<String>>,
    pub allow_local_network: bool,
}

/// A capability grant record for a plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionGrant {
    pub plugin_id: String,
    pub capability: String,
    pub status: PermissionStatus,
    pub constraints: PermissionConstraints,
}

/// Thread-safe in-memory capability grant store.
#[derive(Debug, Clone, Default)]
pub struct PermissionStore {
    grants: Arc<RwLock<HashMap<(String, String), PermissionGrant>>>,
}

impl PermissionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant(&self, grant: PermissionGrant) {
        let mut guard = self.grants.write().expect("permission lock poisoned");
        guard.insert((grant.plugin_id.clone(), grant.capability.clone()), grant);
    }

    pub fn grant_from_manifest(&self, manifest: &PluginManifest, allow_local_network: bool) {
        for cap in &manifest.capabilities {
            let quota_bytes = cap.quota.as_deref().map(parse_quota_to_bytes);
            self.grant(PermissionGrant {
                plugin_id: manifest.id.clone(),
                capability: cap.name.clone(),
                status: PermissionStatus::Granted,
                constraints: PermissionConstraints {
                    quota_bytes,
                    allowed_domains: cap.domains.clone(),
                    allowed_operations: cap.operations.clone(),
                    allow_local_network,
                },
            });
        }
    }

    /// Immediately revokes a specific capability for a plugin (ADR-007 Section 5.3).
    pub fn revoke_capability(&self, plugin_id: &str, capability: &str) {
        let mut guard = self.grants.write().expect("permission lock poisoned");
        let key = (plugin_id.to_string(), capability.to_string());
        if let Some(existing) = guard.get_mut(&key) {
            existing.status = PermissionStatus::Revoked;
        } else {
            guard.insert(
                key,
                PermissionGrant {
                    plugin_id: plugin_id.to_string(),
                    capability: capability.to_string(),
                    status: PermissionStatus::Revoked,
                    constraints: PermissionConstraints::default(),
                },
            );
        }
    }

    pub fn revoke_plugin(&self, plugin_id: &str) {
        let mut guard = self.grants.write().expect("permission lock poisoned");
        guard.retain(|(pid, _), _| pid != plugin_id);
    }

    pub fn check(
        &self,
        plugin_id: &str,
        capability: &str,
        operation: Option<&str>,
    ) -> Result<PermissionGrant, UeeError> {
        let guard = self.grants.read().expect("permission lock poisoned");
        let grant = guard
            .get(&(plugin_id.to_string(), capability.to_string()))
            .cloned()
            .ok_or_else(|| {
                UeeError::PermissionDenied(format!(
                    "Plugin '{plugin_id}' has no grant for capability '{capability}'"
                ))
            })?;

        if grant.status == PermissionStatus::Revoked {
            return Err(UeeError::PermissionDenied(format!(
                "PERMISSION_REVOKED: Capability '{capability}' for plugin '{plugin_id}' has been revoked"
            )));
        }

        if grant.status != PermissionStatus::Granted {
            return Err(UeeError::PermissionDenied(format!(
                "Capability '{capability}' for plugin '{plugin_id}' is {:?}",
                grant.status
            )));
        }

        if let (Some(op), Some(allowed)) = (operation, &grant.constraints.allowed_operations) {
            if !allowed.iter().any(|a| a == op) {
                return Err(UeeError::PermissionDenied(format!(
                    "Operation '{op}' not permitted for '{capability}' on plugin '{plugin_id}'"
                )));
            }
        }

        Ok(grant)
    }
}

/// Trust classification for an extension package (ADR-007 Section 11.1).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[repr(u8)]
pub enum TrustLevel {
    #[default]
    Unknown = 0,
    Unverified = 1,
    Verified = 2,
    TrustedRepository = 3,
    AdministrativelyTrusted = 4,
}

impl TrustLevel {
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Engine-wide extension security policy (ADR-007 Section 15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityPolicy {
    pub allow_unsigned_extensions: bool,
    pub require_signature_for_repositories: bool,
    pub allow_native_extensions: bool,
    pub default_network_policy: String,
    pub default_filesystem_policy: String,
    pub max_concurrent_extensions: usize,
    pub isolate_untrusted_extensions: bool,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            allow_unsigned_extensions: true,
            require_signature_for_repositories: true,
            allow_native_extensions: false,
            default_network_policy: "restricted".to_string(),
            default_filesystem_policy: "deny".to_string(),
            max_concurrent_extensions: 10,
            isolate_untrusted_extensions: true,
        }
    }
}

/// Security audit event category (ADR-007 Section 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityAuditEventType {
    PermissionGranted,
    PermissionDenied,
    PermissionRevoked,
    NetworkAccess,
    StorageAccess,
    RuntimeViolation,
    PackageVerified,
    ExtensionSuspended,
    ExtensionTerminated,
}

/// Outcome of an audited security operation (ADR-007 Section 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecurityAuditResult {
    Success,
    Denied,
    Failed,
}

/// Structured security audit log entry (ADR-007 Section 14).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityAuditEvent {
    pub id: String,
    pub timestamp: String,
    pub extension_id: String,
    pub source_instance_id: Option<String>,
    pub event_type: SecurityAuditEventType,
    pub result: SecurityAuditResult,
    pub details: Option<serde_json::Value>,
}

impl SecurityAuditEvent {
    pub fn new(
        extension_id: impl Into<String>,
        event_type: SecurityAuditEventType,
        result: SecurityAuditResult,
    ) -> Self {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let seq = AUDIT_SEQ.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("audit-{now_ms}-{seq}"),
            timestamp: now_ms.to_string(),
            extension_id: extension_id.into(),
            source_instance_id: None,
            event_type,
            result,
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn with_source_instance(mut self, source_instance_id: impl Into<String>) -> Self {
        self.source_instance_id = Some(source_instance_id.into());
        self
    }
}

/// Recursively redacts sensitive keys (`password`, `token`, `secret`, `cookie`, `authorization`, etc.)
/// inside JSON values so secrets are never persisted in audit logs.
pub fn redact_sensitive_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if SENSITIVE_KEY_PATTERNS.iter().any(|p| lower.contains(p)) {
                    *val = serde_json::Value::String("[REDACTED]".to_string());
                } else {
                    redact_sensitive_value(val);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                redact_sensitive_value(item);
            }
        }
        _ => {}
    }
}

/// Append-only in-memory security audit log with automatic secret redaction.
#[derive(Debug, Clone, Default)]
pub struct SecurityAuditLog {
    events: Arc<RwLock<Vec<SecurityAuditEvent>>>,
}

impl SecurityAuditLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, mut event: SecurityAuditEvent) {
        if let Some(details) = &mut event.details {
            redact_sensitive_value(details);
        }
        let mut guard = self.events.write().expect("audit log lock poisoned");
        guard.push(event);
    }

    pub fn events(&self) -> Vec<SecurityAuditEvent> {
        self.events
            .read()
            .expect("audit log lock poisoned")
            .clone()
    }

    pub fn events_for_extension(&self, extension_id: &str) -> Vec<SecurityAuditEvent> {
        self.events
            .read()
            .expect("audit log lock poisoned")
            .iter()
            .filter(|e| e.extension_id == extension_id)
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.events.read().expect("audit log lock poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Resource or security violation categories for runtime anomaly tracking (ADR-007 Section 13.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationKind {
    Timeout,
    MemoryLimit,
    HttpRateLimit,
    PermissionViolation,
    CrashLoop,
    FilesystemViolation,
}

/// Recommended enforcement action returned by [`AnomalyTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyAction {
    None,
    Warn,
    Suspend,
    Terminate,
}

/// Thresholds controlling when [`AnomalyTracker`] escalates enforcement actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnomalyThresholds {
    pub warn_after: u32,
    pub suspend_after: u32,
    pub terminate_after: u32,
}

impl Default for AnomalyThresholds {
    fn default() -> Self {
        Self {
            warn_after: 3,
            suspend_after: 5,
            terminate_after: 10,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct PluginViolations {
    total: u32,
    by_kind: HashMap<ViolationKind, u32>,
}

/// Tracks repeated timeouts and resource violations per `plugin_id` (ADR-007 Section 13.1).
#[derive(Debug, Clone)]
pub struct AnomalyTracker {
    thresholds: AnomalyThresholds,
    counts: Arc<RwLock<HashMap<String, PluginViolations>>>,
}

impl Default for AnomalyTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl AnomalyTracker {
    pub fn new() -> Self {
        Self::with_thresholds(AnomalyThresholds::default())
    }

    pub fn with_thresholds(thresholds: AnomalyThresholds) -> Self {
        Self {
            thresholds,
            counts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn record_violation(&self, plugin_id: &str, kind: ViolationKind) -> AnomalyAction {
        let mut guard = self.counts.write().expect("anomaly tracker lock poisoned");
        let entry = guard.entry(plugin_id.to_string()).or_default();
        entry.total = entry.total.saturating_add(1);
        let kind_count = entry.by_kind.entry(kind).or_insert(0);
        *kind_count = kind_count.saturating_add(1);

        if entry.total >= self.thresholds.terminate_after {
            AnomalyAction::Terminate
        } else if entry.total >= self.thresholds.suspend_after {
            AnomalyAction::Suspend
        } else if entry.total >= self.thresholds.warn_after {
            AnomalyAction::Warn
        } else {
            AnomalyAction::None
        }
    }

    pub fn violation_count(&self, plugin_id: &str) -> u32 {
        self.counts
            .read()
            .expect("anomaly tracker lock poisoned")
            .get(plugin_id)
            .map(|v| v.total)
            .unwrap_or(0)
    }

    pub fn violation_count_by_kind(&self, plugin_id: &str, kind: ViolationKind) -> u32 {
        self.counts
            .read()
            .expect("anomaly tracker lock poisoned")
            .get(plugin_id)
            .and_then(|v| v.by_kind.get(&kind).copied())
            .unwrap_or(0)
    }

    pub fn reset(&self, plugin_id: &str) {
        let mut guard = self.counts.write().expect("anomaly tracker lock poisoned");
        guard.remove(plugin_id);
    }
}

pub fn parse_quota_to_bytes(quota: &str) -> u64 {
    const DEFAULT_QUOTA: u64 = 10 * 1024 * 1024;
    let trimmed = quota.trim().to_ascii_uppercase();
    if let Some(num) = trimmed.strip_suffix("KB") {
        return num.parse::<u64>().map(|v| v * 1024).unwrap_or(DEFAULT_QUOTA);
    }
    if let Some(num) = trimmed.strip_suffix("MB") {
        return num
            .parse::<u64>()
            .map(|v| v * 1024 * 1024)
            .unwrap_or(DEFAULT_QUOTA);
    }
    if let Some(num) = trimmed.strip_suffix("GB") {
        return num
            .parse::<u64>()
            .map(|v| v * 1024 * 1024 * 1024)
            .unwrap_or(DEFAULT_QUOTA);
    }
    DEFAULT_QUOTA
}

pub fn is_domain_allowed(host: &str, allowed_domains: &[String]) -> bool {
    let host_lower = host.to_ascii_lowercase();
    allowed_domains.iter().any(|pattern| {
        let p = pattern.to_ascii_lowercase();
        if p == "*" {
            return true;
        }
        if let Some(suffix) = p.strip_prefix("*.") {
            host_lower == suffix || host_lower.ends_with(&format!(".{suffix}"))
        } else {
            host_lower == p
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_grants_and_domain_matching() {
        let store = PermissionStore::new();
        store.grant(PermissionGrant {
            plugin_id: "org.miyunadev.test".into(),
            capability: "network.fetch".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints {
                quota_bytes: Some(parse_quota_to_bytes("10MB")),
                allowed_domains: Some(vec!["*.example.com".into()]),
                allowed_operations: Some(vec!["fetch".into()]),
                allow_local_network: false,
            },
        });

        assert!(store
            .check("org.miyunadev.test", "network.fetch", Some("fetch"))
            .is_ok());
        assert!(store
            .check("org.miyunadev.test", "network.fetch", Some("delete"))
            .is_err());
        assert!(store
            .check("org.miyunadev.other", "network.fetch", None)
            .is_err());
        assert!(is_domain_allowed(
            "api.example.com",
            &["*.example.com".into()]
        ));
        assert!(!is_domain_allowed("evil.com", &["*.example.com".into()]));
    }

    #[test]
    fn revoke_capability_immediately_fails_with_permission_revoked() {
        let store = PermissionStore::new();
        store.grant(PermissionGrant {
            plugin_id: "org.miyunadev.test".into(),
            capability: "network.http".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        });
        assert!(store
            .check("org.miyunadev.test", "network.http", None)
            .is_ok());

        store.revoke_capability("org.miyunadev.test", "network.http");
        let err = store
            .check("org.miyunadev.test", "network.http", None)
            .unwrap_err();
        assert!(matches!(err, UeeError::PermissionDenied(_)));
        assert!(
            err.to_string().contains("PERMISSION_REVOKED"),
            "expected PERMISSION_REVOKED in error, got: {err}"
        );
    }

    #[test]
    fn trust_level_ordering_and_security_policy_defaults() {
        assert!(TrustLevel::Unknown < TrustLevel::Unverified);
        assert!(TrustLevel::Unverified < TrustLevel::Verified);
        assert!(TrustLevel::Verified < TrustLevel::TrustedRepository);
        assert!(TrustLevel::TrustedRepository < TrustLevel::AdministrativelyTrusted);
        assert_eq!(TrustLevel::Unknown.as_u8(), 0);
        assert_eq!(TrustLevel::AdministrativelyTrusted.as_u8(), 4);

        let policy = SecurityPolicy::default();
        assert!(policy.allow_unsigned_extensions);
        assert!(policy.require_signature_for_repositories);
        assert!(!policy.allow_native_extensions);
        assert_eq!(policy.default_network_policy, "restricted");
        assert_eq!(policy.default_filesystem_policy, "deny");
        assert_eq!(policy.max_concurrent_extensions, 10);
        assert!(policy.isolate_untrusted_extensions);
    }

    #[test]
    fn audit_log_redacts_sensitive_keys_recursively() {
        let log = SecurityAuditLog::new();
        let event = SecurityAuditEvent::new(
            "org.miyunadev.test",
            SecurityAuditEventType::NetworkAccess,
            SecurityAuditResult::Success,
        )
        .with_source_instance("src-1")
        .with_details(serde_json::json!({
            "url": "https://example.com/api",
            "password": "my-secret-password",
            "authToken": "bearer-123",
            "nested": {
                "cookie": "session=xyz",
                "authorization": "Bearer abc",
                "clientSecret": "s3cr3t",
                "safeField": "visible"
            },
            "items": [
                { "token": "item-tok", "status": 200 }
            ]
        }));

        log.record(event);
        let events = log.events_for_extension("org.miyunadev.test");
        assert_eq!(events.len(), 1);
        let details = events[0].details.as_ref().unwrap();
        assert_eq!(details["url"], "https://example.com/api");
        assert_eq!(details["password"], "[REDACTED]");
        assert_eq!(details["authToken"], "[REDACTED]");
        assert_eq!(details["nested"]["cookie"], "[REDACTED]");
        assert_eq!(details["nested"]["authorization"], "[REDACTED]");
        assert_eq!(details["nested"]["clientSecret"], "[REDACTED]");
        assert_eq!(details["nested"]["safeField"], "visible");
        assert_eq!(details["items"][0]["token"], "[REDACTED]");
        assert_eq!(details["items"][0]["status"], 200);
    }

    #[test]
    fn anomaly_tracker_escalates_and_resets() {
        let tracker = AnomalyTracker::with_thresholds(AnomalyThresholds {
            warn_after: 2,
            suspend_after: 4,
            terminate_after: 6,
        });

        assert_eq!(
            tracker.record_violation("ext.a", ViolationKind::Timeout),
            AnomalyAction::None
        );
        assert_eq!(
            tracker.record_violation("ext.a", ViolationKind::Timeout),
            AnomalyAction::Warn
        );
        assert_eq!(
            tracker.record_violation("ext.a", ViolationKind::MemoryLimit),
            AnomalyAction::Warn
        );
        assert_eq!(
            tracker.record_violation("ext.a", ViolationKind::Timeout),
            AnomalyAction::Suspend
        );
        assert_eq!(tracker.violation_count("ext.a"), 4);
        assert_eq!(
            tracker.violation_count_by_kind("ext.a", ViolationKind::Timeout),
            3
        );

        tracker.record_violation("ext.a", ViolationKind::CrashLoop);
        assert_eq!(
            tracker.record_violation("ext.a", ViolationKind::CrashLoop),
            AnomalyAction::Terminate
        );

        tracker.reset("ext.a");
        assert_eq!(tracker.violation_count("ext.a"), 0);
    }
}
