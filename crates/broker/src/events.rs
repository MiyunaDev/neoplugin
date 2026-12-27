//! Standard UEE event envelope and naming validation (ADR-018 Section 4).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};
use uee_core::UeeError;
use uuid::Uuid;

/// Delivery guarantee mode for a UEE event (ADR-018 Section 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DeliveryMode {
    /// Best-effort at-most-once delivery; may be dropped under backpressure.
    #[default]
    Ephemeral,
    /// Stored in `PersistentEventJournal` with sequence numbers and acknowledgements.
    Persistent,
}

/// Delivery metadata attached to a `UeeEvent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventDelivery {
    pub mode: DeliveryMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
}

/// Originating component/extension/source of an event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSource {
    pub component: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
}

impl EventSource {
    /// Creates an event source attributed to a core component.
    pub fn core(component: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            extension_id: None,
            source_id: None,
            source_instance_id: None,
        }
    }

    /// Creates an event source attributed to an extension.
    pub fn extension(extension_id: impl Into<String>) -> Self {
        Self {
            component: "extension".into(),
            extension_id: Some(extension_id.into()),
            source_id: None,
            source_instance_id: None,
        }
    }
}

/// Optional target narrowing who should receive the event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventTarget {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
}

/// Standard UEE event envelope (ADR-018 Section 4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UeeEvent<T = Value> {
    pub event_id: String,
    pub event_type: String,
    pub event_version: u32,
    pub timestamp: String,
    pub source: EventSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<EventTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub causation_id: Option<String>,
    pub payload: T,
    #[serde(default)]
    pub delivery: EventDelivery,
}

impl<T> UeeEvent<T> {
    /// Creates a new ephemeral `UeeEvent` (v1) with a generated UUID and UTC-like epoch timestamp.
    pub fn new(event_type: impl Into<String>, source: EventSource, payload: T) -> Self {
        Self {
            event_id: Uuid::new_v4().to_string(),
            event_type: event_type.into(),
            event_version: 1,
            timestamp: current_timestamp_string(),
            source,
            target: None,
            correlation_id: None,
            causation_id: None,
            payload,
            delivery: EventDelivery::default(),
        }
    }

    /// Sets the event version.
    pub fn with_version(mut self, version: u32) -> Self {
        self.event_version = version;
        self
    }

    /// Sets an explicit target for the event.
    pub fn with_target(mut self, target: EventTarget) -> Self {
        self.target = Some(target);
        self
    }

    /// Sets the correlation ID for distributed tracing.
    pub fn with_correlation(mut self, correlation_id: impl Into<String>) -> Self {
        self.correlation_id = Some(correlation_id.into());
        self
    }

    /// Sets the causation ID linking this event to a prior event or command.
    pub fn with_causation(mut self, causation_id: impl Into<String>) -> Self {
        self.causation_id = Some(causation_id.into());
        self
    }

    /// Marks this event for persistent journal delivery.
    pub fn with_persistent(mut self) -> Self {
        self.delivery.mode = DeliveryMode::Persistent;
        self
    }

    /// Extracts the top-level domain segment (e.g., `"download"` from `"download.completed"`).
    pub fn domain(&self) -> &str {
        self.event_type
            .split('.')
            .next()
            .unwrap_or(&self.event_type)
    }

    /// Maps the typed payload into another type (e.g. `serde_json::Value`).
    pub fn try_map_payload<U, E>(
        self,
        f: impl FnOnce(T) -> Result<U, E>,
    ) -> Result<UeeEvent<U>, E> {
        Ok(UeeEvent {
            event_id: self.event_id,
            event_type: self.event_type,
            event_version: self.event_version,
            timestamp: self.timestamp,
            source: self.source,
            target: self.target,
            correlation_id: self.correlation_id,
            causation_id: self.causation_id,
            payload: f(self.payload)?,
            delivery: self.delivery,
        })
    }
}

impl<T: Serialize> UeeEvent<T> {
    /// Converts a typed `UeeEvent<T>` into a `UeeEvent<Value>` for cross-runtime serialization.
    pub fn into_json_event(self) -> Result<UeeEvent<Value>, UeeError> {
        self.try_map_payload(|p| serde_json::to_value(p).map_err(|e| UeeError::Internal(e.to_string())))
    }
}

/// Validates that an event type follows lowercase dot-notation `<domain>.<resource>[.<action>]`.
pub fn validate_event_type(event_type: &str) -> Result<(), UeeError> {
    if event_type.is_empty() || event_type.len() > 128 {
        return Err(UeeError::Validation(
            "Event type must be between 1 and 128 characters".into(),
        ));
    }
    let segments: Vec<&str> = event_type.split('.').collect();
    if segments.len() < 2 {
        return Err(UeeError::Validation(format!(
            "Event type '{event_type}' must use dot notation (<domain>.<action>)"
        )));
    }
    for seg in segments {
        if seg.is_empty()
            || !seg
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(UeeError::Validation(format!(
                "Event type '{event_type}' contains invalid segment '{seg}'; must be lowercase alphanumeric, '-', or '_'"
            )));
        }
    }
    Ok(())
}

/// Returns a monotonic-friendly UTC epoch-milliseconds string.
pub(crate) fn current_timestamp_string() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{millis}ms")
}

/// Returns current UNIX epoch seconds.
pub(crate) fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
