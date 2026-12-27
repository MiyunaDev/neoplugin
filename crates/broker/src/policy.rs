//! Event policy, reserved namespace enforcement, payload redaction, and resource protection (ADR-018 Section 16).

use crate::events::{validate_event_type, UeeEvent};
use crate::subscription::SubscriptionOwner;
use serde_json::Value;
use uee_core::UeeError;
use uee_permissions::PermissionStore;

/// Reserved system event namespaces that only Core may publish (ADR-018 Section 16.1).
pub const RESERVED_EVENT_NAMESPACES: &[&str] = &[
    "engine.",
    "extension.",
    "runtime.",
    "permission.",
    "security.",
    "repository.",
    "authentication.",
];

/// Sensitive field keys redacted before events cross trust boundaries.
const SENSITIVE_FIELD_KEYS: &[&str] = &[
    "password",
    "token",
    "secret",
    "cookie",
    "cookies",
    "authorization",
    "api_key",
    "apikey",
    "credential",
    "credentials",
    "raw_headers",
    "rawheaders",
];

/// Identity of the entity publishing an event, established by Core from execution context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventPublisherKind {
    Core,
    Extension(String),
    Host,
}

/// Policy configuration for `EventPolicyManager`.
#[derive(Debug, Clone)]
pub struct EventPolicyConfig {
    pub max_payload_bytes: usize,
    pub max_subscriptions_per_extension: usize,
}

impl Default for EventPolicyConfig {
    fn default() -> Self {
        Self {
            max_payload_bytes: 1024 * 1024, // 1 MiB
            max_subscriptions_per_extension: 64,
        }
    }
}

/// Enforces namespace reservations, payload limits, sensitive field redaction, and subscription authorization.
#[derive(Debug, Clone)]
pub struct EventPolicyManager {
    config: EventPolicyConfig,
}

impl Default for EventPolicyManager {
    fn default() -> Self {
        Self::new(EventPolicyConfig::default())
    }
}

impl EventPolicyManager {
    pub fn new(config: EventPolicyConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &EventPolicyConfig {
        &self.config
    }

    /// Validates that `publisher` is allowed to publish `event` and that the payload satisfies size limits.
    pub fn authorize_publish(
        &self,
        publisher: &EventPublisherKind,
        event: &UeeEvent<Value>,
    ) -> Result<(), UeeError> {
        validate_event_type(&event.event_type)?;

        // Check payload size limit.
        let serialized_len = serde_json::to_vec(&event.payload)
            .map(|v| v.len())
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        if serialized_len > self.config.max_payload_bytes {
            return Err(UeeError::QuotaExceeded(format!(
                "Event payload size {serialized_len} bytes exceeds limit of {} bytes",
                self.config.max_payload_bytes
            )));
        }

        match publisher {
            EventPublisherKind::Core => Ok(()),
            EventPublisherKind::Host => {
                // Host cannot spoof core extension/security/permission lifecycle events.
                if event.event_type.starts_with("security.")
                    || event.event_type.starts_with("permission.")
                {
                    return Err(UeeError::Security(format!(
                        "Host cannot publish reserved namespace event '{}'",
                        event.event_type
                    )));
                }
                Ok(())
            }
            EventPublisherKind::Extension(ext_id) => {
                // Ensure extension cannot spoof another publisher identity in source.
                if event.source.extension_id.as_deref() != Some(ext_id.as_str()) {
                    return Err(UeeError::Security(format!(
                        "Extension '{ext_id}' cannot publish event with mismatched source '{:?}'",
                        event.source.extension_id
                    )));
                }

                // Extensions may publish under `extension.<extension-id>.custom.*`.
                let allowed_custom_prefix = format!("extension.{ext_id}.custom.");
                if event.event_type.starts_with(&allowed_custom_prefix) {
                    let remainder = &event.event_type[allowed_custom_prefix.len()..];
                    if remainder.is_empty() {
                        return Err(UeeError::Validation(
                            "Custom extension event must have a name after '.custom.'".into(),
                        ));
                    }
                    return Ok(());
                }

                // Block all reserved system namespaces.
                for reserved in RESERVED_EVENT_NAMESPACES {
                    if event.event_type.starts_with(reserved) {
                        return Err(UeeError::Security(format!(
                            "Extension '{ext_id}' is not permitted to publish reserved event '{}'",
                            event.event_type
                        )));
                    }
                }

                Ok(())
            }
        }
    }

    /// Authorizes a subscriber to subscribe to `event_type`.
    pub fn authorize_subscribe(
        &self,
        owner: &SubscriptionOwner,
        event_type: &str,
        permissions: Option<&PermissionStore>,
    ) -> Result<(), UeeError> {
        if event_type.is_empty() {
            return Err(UeeError::Validation("Event type pattern cannot be empty".into()));
        }

        if let Some(ext_id) = &owner.extension_id {
            // Security & internal runtime diagnostics are never exposed to arbitrary extensions.
            if event_type.starts_with("security.") || event_type == "*" {
                return Err(UeeError::PermissionDenied(format!(
                    "Extension '{ext_id}' cannot subscribe to '{event_type}'"
                )));
            }
            if let Some(store) = permissions {
                // If an extension subscribes to events, check `events.subscribe` if granted/enforced.
                if let Err(err) = store.check(ext_id, "events.subscribe", Some(event_type)) {
                    // Allow custom self-events without explicit capability if no permission entry exists,
                    // otherwise enforce permission denial.
                    let own_custom = format!("extension.{ext_id}.custom.");
                    if !event_type.starts_with(&own_custom) {
                        return Err(err);
                    }
                }
            }
        }

        Ok(())
    }

    /// Redacts sensitive keys recursively from a JSON payload before crossing trust boundaries.
    pub fn redact_payload(payload: &Value) -> Value {
        match payload {
            Value::Object(map) => {
                let mut out = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    let lower = k.to_ascii_lowercase();
                    if SENSITIVE_FIELD_KEYS.iter().any(|pat| lower.contains(pat)) {
                        out.insert(k.clone(), Value::String("[REDACTED]".into()));
                    } else {
                        out.insert(k.clone(), Self::redact_payload(v));
                    }
                }
                Value::Object(out)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(Self::redact_payload).collect()),
            other => other.clone(),
        }
    }
}
