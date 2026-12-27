//! Extension and Source Instance lifecycle state machines (ADR-016 §3, §14).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};
use uee_core::{PluginState, UeeError};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Full extension lifecycle state machine (ADR-016 §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExtensionLifecycleState {
    Uninstalled,
    Installed,
    Registered,
    Initializing,
    Ready,
    Suspended,
    Unloading,
    Failed,
    Disabled,
    Updating,
    Crashed,
    Recovering,
    Blocked,
}

impl ExtensionLifecycleState {
    /// Checks whether transitioning from `self` to `next` is valid.
    pub fn can_transition_to(self, next: Self) -> bool {
        use ExtensionLifecycleState::*;
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Uninstalled, Installed)
                | (Installed, Registered)
                | (Installed, Uninstalled)
                | (Installed, Disabled)
                | (Installed, Blocked)
                | (Installed, Updating)
                | (Registered, Initializing)
                | (Registered, Disabled)
                | (Registered, Blocked)
                | (Registered, Updating)
                | (Registered, Unloading)
                | (Initializing, Ready)
                | (Initializing, Failed)
                | (Initializing, Crashed)
                | (Initializing, Unloading)
                | (Ready, Suspended)
                | (Ready, Unloading)
                | (Ready, Failed)
                | (Ready, Disabled)
                | (Ready, Updating)
                | (Ready, Crashed)
                | (Ready, Blocked)
                | (Suspended, Ready)
                | (Suspended, Initializing)
                | (Suspended, Unloading)
                | (Suspended, Disabled)
                | (Suspended, Updating)
                | (Unloading, Installed)
                | (Unloading, Uninstalled)
                | (Unloading, Failed)
                | (Crashed, Recovering)
                | (Crashed, Failed)
                | (Crashed, Disabled)
                | (Crashed, Unloading)
                | (Recovering, Initializing)
                | (Recovering, Ready)
                | (Recovering, Failed)
                | (Recovering, Disabled)
                | (Failed, Recovering)
                | (Failed, Initializing)
                | (Failed, Registered)
                | (Failed, Disabled)
                | (Failed, Unloading)
                | (Failed, Installed)
                | (Disabled, Registered)
                | (Disabled, Installed)
                | (Disabled, Uninstalled)
                | (Blocked, Registered)
                | (Blocked, Disabled)
                | (Blocked, Uninstalled)
                | (Updating, Registered)
                | (Updating, Initializing)
                | (Updating, Ready)
                | (Updating, Failed)
                | (Updating, Installed)
        )
    }

    /// Transitions to `next` or returns `UeeError::Validation`.
    pub fn transition(self, next: Self) -> Result<Self, UeeError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(UeeError::Validation(format!(
                "Invalid extension lifecycle transition from {self:?} to {next:?}"
            )))
        }
    }

    /// Maps the detailed ADR-016 state to the legacy `PluginState` for backward compatibility.
    pub fn to_plugin_state(self) -> PluginState {
        match self {
            Self::Uninstalled | Self::Installed => PluginState::Installed,
            Self::Registered | Self::Suspended | Self::Disabled | Self::Blocked => {
                PluginState::Inactive
            }
            Self::Initializing | Self::Recovering | Self::Updating => PluginState::Activating,
            Self::Ready => PluginState::Active,
            Self::Unloading => PluginState::Deactivating,
            Self::Failed | Self::Crashed => PluginState::Error,
        }
    }
}

/// Manages extension lifecycle states and transactional updates (ADR-016 §14.2).
#[derive(Debug, Default)]
pub struct ExtensionLifecycleManager {
    states: RwLock<HashMap<String, ExtensionLifecycleState>>,
    updating_backup: RwLock<HashMap<String, ExtensionLifecycleState>>,
}

impl ExtensionLifecycleManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_initial(&self, extension_id: impl Into<String>, state: ExtensionLifecycleState) {
        self.states
            .write()
            .expect("lifecycle states lock poisoned")
            .insert(extension_id.into(), state);
    }

    pub fn state(&self, extension_id: &str) -> Option<ExtensionLifecycleState> {
        self.states
            .read()
            .expect("lifecycle states lock poisoned")
            .get(extension_id)
            .copied()
    }

    pub fn transition(
        &self,
        extension_id: &str,
        next: ExtensionLifecycleState,
    ) -> Result<ExtensionLifecycleState, UeeError> {
        let mut guard = self.states.write().expect("lifecycle states lock poisoned");
        let current = guard
            .get(extension_id)
            .copied()
            .unwrap_or(ExtensionLifecycleState::Uninstalled);
        let updated = current.transition(next)?;
        guard.insert(extension_id.to_string(), updated);
        Ok(updated)
    }

    /// Begins a transactional update, saving the previous state for rollback.
    pub fn begin_update(&self, extension_id: &str) -> Result<(), UeeError> {
        let current = self
            .state(extension_id)
            .unwrap_or(ExtensionLifecycleState::Installed);
        self.transition(extension_id, ExtensionLifecycleState::Updating)?;
        self.updating_backup
            .write()
            .expect("updating backup lock poisoned")
            .insert(extension_id.to_string(), current);
        Ok(())
    }

    /// Commits an update by transitioning from `Updating` to `Ready` (or `Registered`).
    pub fn commit_update(
        &self,
        extension_id: &str,
        target_state: ExtensionLifecycleState,
    ) -> Result<ExtensionLifecycleState, UeeError> {
        if self.state(extension_id) != Some(ExtensionLifecycleState::Updating) {
            return Err(UeeError::Validation(format!(
                "Extension '{extension_id}' is not in Updating state"
            )));
        }
        let next = self.transition(extension_id, target_state)?;
        self.updating_backup
            .write()
            .expect("updating backup lock poisoned")
            .remove(extension_id);
        Ok(next)
    }

    /// Rolls back a failed update to the prior state.
    pub fn rollback_update(&self, extension_id: &str) -> Result<ExtensionLifecycleState, UeeError> {
        let prior = self
            .updating_backup
            .write()
            .expect("updating backup lock poisoned")
            .remove(extension_id)
            .unwrap_or(ExtensionLifecycleState::Failed);
        self.states
            .write()
            .expect("lifecycle states lock poisoned")
            .insert(extension_id.to_string(), prior);
        Ok(prior)
    }
}

/// Independent lifecycle states for a Source Instance (ADR-016 §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceInstanceState {
    Created,
    Initializing,
    Ready,
    Active,
    Idle,
    Suspending,
    Suspended,
    Disposing,
    Destroyed,
    Failed,
    Disabled,
    Recovering,
}

impl SourceInstanceState {
    pub fn can_transition_to(self, next: Self) -> bool {
        use SourceInstanceState::*;
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Created, Initializing)
                | (Created, Disposing)
                | (Created, Disabled)
                | (Initializing, Ready)
                | (Initializing, Failed)
                | (Initializing, Disposing)
                | (Ready, Active)
                | (Ready, Idle)
                | (Ready, Suspending)
                | (Ready, Disposing)
                | (Ready, Failed)
                | (Ready, Disabled)
                | (Active, Idle)
                | (Active, Ready)
                | (Active, Suspending)
                | (Active, Disposing)
                | (Active, Failed)
                | (Idle, Active)
                | (Idle, Ready)
                | (Idle, Suspending)
                | (Idle, Disposing)
                | (Idle, Disabled)
                | (Suspending, Suspended)
                | (Suspending, Failed)
                | (Suspending, Disposing)
                | (Suspended, Initializing)
                | (Suspended, Ready)
                | (Suspended, Disposing)
                | (Suspended, Disabled)
                | (Failed, Recovering)
                | (Failed, Disposing)
                | (Failed, Disabled)
                | (Recovering, Initializing)
                | (Recovering, Ready)
                | (Recovering, Failed)
                | (Disabled, Initializing)
                | (Disabled, Disposing)
                | (Disposing, Destroyed)
                | (Disposing, Failed)
        )
    }

    pub fn transition(self, next: Self) -> Result<Self, UeeError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(UeeError::Validation(format!(
                "Invalid source instance transition from {self:?} to {next:?}"
            )))
        }
    }
}

/// Isolated runtime metadata for a single source instance (ADR-016 §3.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInstanceRecord {
    pub instance_id: String,
    pub extension_id: String,
    pub source_id: String,
    pub state: SourceInstanceState,
    pub storage_namespace: String,
    pub config: Value,
    pub created_at_ms: u64,
}

/// Manages independent source instances with isolated state, config, and storage namespaces.
#[derive(Debug, Default)]
pub struct SourceInstanceManager {
    instances: RwLock<HashMap<String, SourceInstanceRecord>>,
}

impl SourceInstanceManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a new isolated source instance in `Created` state.
    pub fn create_instance(
        &self,
        instance_id: impl Into<String>,
        extension_id: impl Into<String>,
        source_id: impl Into<String>,
        config: Value,
    ) -> Result<SourceInstanceRecord, UeeError> {
        let instance_id = instance_id.into();
        let extension_id = extension_id.into();
        let source_id = source_id.into();
        let mut guard = self
            .instances
            .write()
            .expect("source instances lock poisoned");
        if guard.contains_key(&instance_id) {
            return Err(UeeError::Validation(format!(
                "Source instance '{instance_id}' already exists"
            )));
        }
        let record = SourceInstanceRecord {
            storage_namespace: format!("{extension_id}::{source_id}::{instance_id}"),
            instance_id: instance_id.clone(),
            extension_id,
            source_id,
            state: SourceInstanceState::Created,
            config,
            created_at_ms: now_ms(),
        };
        guard.insert(instance_id, record.clone());
        Ok(record)
    }

    pub fn transition_instance(
        &self,
        instance_id: &str,
        next: SourceInstanceState,
    ) -> Result<SourceInstanceRecord, UeeError> {
        let mut guard = self
            .instances
            .write()
            .expect("source instances lock poisoned");
        let rec = guard.get_mut(instance_id).ok_or_else(|| {
            UeeError::NotFound(format!("Source instance '{instance_id}' not found"))
        })?;
        rec.state = rec.state.transition(next)?;
        Ok(rec.clone())
    }

    pub fn get_instance(&self, instance_id: &str) -> Option<SourceInstanceRecord> {
        self.instances
            .read()
            .expect("source instances lock poisoned")
            .get(instance_id)
            .cloned()
    }

    pub fn list_for_extension(&self, extension_id: &str) -> Vec<SourceInstanceRecord> {
        self.instances
            .read()
            .expect("source instances lock poisoned")
            .values()
            .filter(|r| r.extension_id == extension_id)
            .cloned()
            .collect()
    }

    /// Transitions all non-destroyed instances of an extension to `Destroyed`.
    pub fn dispose_extension_instances(&self, extension_id: &str) -> usize {
        let mut guard = self
            .instances
            .write()
            .expect("source instances lock poisoned");
        let mut disposed = 0;
        for rec in guard.values_mut() {
            if rec.extension_id == extension_id && rec.state != SourceInstanceState::Destroyed {
                let _ = rec.state.transition(SourceInstanceState::Disposing);
                rec.state = SourceInstanceState::Destroyed;
                disposed += 1;
            }
        }
        disposed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extension_lifecycle_transitions_and_transactional_update() {
        let mgr = ExtensionLifecycleManager::new();
        mgr.set_initial("ext.a", ExtensionLifecycleState::Installed);
        assert_eq!(
            mgr.transition("ext.a", ExtensionLifecycleState::Registered)
                .unwrap(),
            ExtensionLifecycleState::Registered
        );
        assert_eq!(
            mgr.transition("ext.a", ExtensionLifecycleState::Initializing)
                .unwrap(),
            ExtensionLifecycleState::Initializing
        );
        assert_eq!(
            mgr.transition("ext.a", ExtensionLifecycleState::Ready)
                .unwrap(),
            ExtensionLifecycleState::Ready
        );

        // Invalid direct jump Ready -> Uninstalled
        assert!(mgr
            .transition("ext.a", ExtensionLifecycleState::Uninstalled)
            .is_err());

        // Transactional update + rollback
        mgr.begin_update("ext.a").unwrap();
        assert_eq!(mgr.state("ext.a"), Some(ExtensionLifecycleState::Updating));
        let rolled = mgr.rollback_update("ext.a").unwrap();
        assert_eq!(rolled, ExtensionLifecycleState::Ready);

        // Transactional update + commit
        mgr.begin_update("ext.a").unwrap();
        let committed = mgr
            .commit_update("ext.a", ExtensionLifecycleState::Ready)
            .unwrap();
        assert_eq!(committed, ExtensionLifecycleState::Ready);
    }

    #[test]
    fn source_instance_isolation_and_lifecycle() {
        let mgr = SourceInstanceManager::new();
        let a1 = mgr
            .create_instance("inst-1", "ext.a", "src.1", json!({"account": "alice"}))
            .unwrap();
        let a2 = mgr
            .create_instance("inst-2", "ext.a", "src.1", json!({"account": "bob"}))
            .unwrap();

        assert_ne!(a1.storage_namespace, a2.storage_namespace);
        mgr.transition_instance("inst-1", SourceInstanceState::Initializing)
            .unwrap();
        mgr.transition_instance("inst-1", SourceInstanceState::Ready)
            .unwrap();
        mgr.transition_instance("inst-1", SourceInstanceState::Active)
            .unwrap();

        assert_eq!(
            mgr.get_instance("inst-2").unwrap().state,
            SourceInstanceState::Created
        );
        assert_eq!(mgr.dispose_extension_instances("ext.a"), 2);
        assert_eq!(
            mgr.get_instance("inst-1").unwrap().state,
            SourceInstanceState::Destroyed
        );
    }
}
