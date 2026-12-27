//! Configuration watcher, reload strategies, change events, and point-in-time snapshots (ADR-019 Section 10).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::broadcast;

/// Controls how a configuration field change takes effect at runtime (ADR-019 Section 10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReloadStrategy {
    /// Applied immediately to active state.
    #[default]
    Immediate,
    /// Applied starting with the next request / new execution snapshot.
    NextRequest,
    /// Requires runtime or source reinitialization.
    Reinitialize,
    /// Requires full engine/component restart.
    RestartRequired,
    /// Cannot be modified while running.
    Immutable,
}

/// Event emitted when configuration changes (ADR-019 Section 10.1).
///
/// Never carries secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationChangedEvent {
    pub event_type: String,
    pub scope_type: String,
    pub scope_id: String,
    pub namespace: String,
    pub changed_keys: Vec<String>,
    pub revision: u64,
    pub reload_strategy: ReloadStrategy,
}

impl ConfigurationChangedEvent {
    pub fn new(
        scope_type: impl Into<String>,
        scope_id: impl Into<String>,
        namespace: impl Into<String>,
        changed_keys: Vec<String>,
        revision: u64,
        reload_strategy: ReloadStrategy,
    ) -> Self {
        Self {
            event_type: "configuration.changed".into(),
            scope_type: scope_type.into(),
            scope_id: scope_id.into(),
            namespace: namespace.into(),
            changed_keys,
            revision,
            reload_strategy,
        }
    }
}

/// Broadcasts `ConfigurationChangedEvent` notifications to interested watchers.
pub struct ConfigurationWatcher {
    tx: broadcast::Sender<ConfigurationChangedEvent>,
}

impl Default for ConfigurationWatcher {
    fn default() -> Self {
        Self::new(128)
    }
}

impl ConfigurationWatcher {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ConfigurationChangedEvent> {
        self.tx.subscribe()
    }

    pub fn notify(&self, event: ConfigurationChangedEvent) -> usize {
        self.tx.send(event).unwrap_or(0)
    }
}

/// Immutable point-in-time configuration snapshot bound to an execution context (ADR-019 Section 10.3).
///
/// Guarantees a single in-flight request observes a consistent revision without mid-request tearing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationSnapshot {
    pub namespace: String,
    pub revision: u64,
    pub values: Map<String, Value>,
}

impl ConfigurationSnapshot {
    pub fn new(namespace: impl Into<String>, revision: u64, values: Map<String, Value>) -> Self {
        Self {
            namespace: namespace.into(),
            revision,
            values,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }
}
