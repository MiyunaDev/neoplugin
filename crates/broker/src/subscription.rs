//! Event subscription model, scope lifecycle cleanup, and Core-side filtering (ADR-018 Section 8).

use crate::events::{DeliveryMode, UeeEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::RwLock;
use uee_core::UeeError;
use uuid::Uuid;

/// Visibility and lifecycle scope of an event subscription (ADR-018 Section 8.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionScope {
    Engine,
    Extension(String),
    Source(String),
    SourceInstance(String),
    Host(String),
    Session(String),
}

/// Owner identity for a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionOwner {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Core-evaluated event filter criteria (ADR-018 Section 8.2).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default)]
    pub metadata: HashMap<String, Value>,
}

impl EventFilter {
    /// Returns `true` if `event` satisfies all filter constraints.
    pub fn matches(&self, event: &UeeEvent<Value>) -> bool {
        if let Some(ext) = &self.extension_id {
            if event.source.extension_id.as_deref() != Some(ext.as_str()) {
                return false;
            }
        }
        if let Some(src) = &self.source_id {
            if event.source.source_id.as_deref() != Some(src.as_str()) {
                return false;
            }
        }
        if let Some(inst) = &self.source_instance_id {
            if event.source.source_instance_id.as_deref() != Some(inst.as_str()) {
                return false;
            }
        }
        if let Some(cat) = &self.category {
            if event.domain() != cat {
                return false;
            }
        }
        if !self.metadata.is_empty() {
            let Some(obj) = event.payload.as_object() else {
                return false;
            };
            for (k, expected) in &self.metadata {
                if obj.get(k) != Some(expected) {
                    return false;
                }
            }
        }
        true
    }
}

/// Registered event subscription descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSubscription {
    pub subscription_id: String,
    pub event_type: String,
    pub scope: SubscriptionScope,
    pub owner: SubscriptionOwner,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<EventFilter>,
    pub delivery_mode: DeliveryMode,
    pub once: bool,
    pub active: bool,
}

/// Manages active subscriptions, Core-side filtering, and automatic lifecycle cleanup.
pub struct EventSubscriptionManager {
    max_per_extension: usize,
    subscriptions: RwLock<HashMap<String, EventSubscription>>,
}

impl Default for EventSubscriptionManager {
    fn default() -> Self {
        Self::new(64)
    }
}

impl EventSubscriptionManager {
    pub fn new(max_per_extension: usize) -> Self {
        Self {
            max_per_extension: max_per_extension.max(1),
            subscriptions: RwLock::new(HashMap::new()),
        }
    }

    /// Registers a new subscription, enforcing per-extension subscription limits.
    pub fn subscribe(
        &self,
        event_type: impl Into<String>,
        scope: SubscriptionScope,
        owner: SubscriptionOwner,
        filter: Option<EventFilter>,
        delivery_mode: DeliveryMode,
        once: bool,
    ) -> Result<EventSubscription, UeeError> {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        if let Some(ext_id) = &owner.extension_id {
            let count = guard
                .values()
                .filter(|s| s.active && s.owner.extension_id.as_deref() == Some(ext_id.as_str()))
                .count();
            if count >= self.max_per_extension {
                return Err(UeeError::QuotaExceeded(format!(
                    "Extension '{ext_id}' exceeded maximum active subscriptions ({})",
                    self.max_per_extension
                )));
            }
        }

        let sub = EventSubscription {
            subscription_id: Uuid::new_v4().to_string(),
            event_type: event_type.into(),
            scope,
            owner,
            filter,
            delivery_mode,
            once,
            active: true,
        };
        guard.insert(sub.subscription_id.clone(), sub.clone());
        Ok(sub)
    }

    /// Removes a subscription by ID. Returns `true` if it existed.
    pub fn unsubscribe(&self, subscription_id: &str) -> bool {
        self.subscriptions
            .write()
            .expect("subscriptions lock poisoned")
            .remove(subscription_id)
            .is_some()
    }

    /// Automatically removes all subscriptions owned by or scoped to an unloaded extension.
    pub fn cleanup_extension(&self, extension_id: &str) -> usize {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        let before = guard.len();
        guard.retain(|_, sub| {
            let matches_scope = matches!(&sub.scope, SubscriptionScope::Extension(id) if id == extension_id);
            let matches_owner = sub.owner.extension_id.as_deref() == Some(extension_id);
            !(matches_scope || matches_owner)
        });
        before - guard.len()
    }

    /// Automatically removes all subscriptions for a disposed source instance.
    pub fn cleanup_source_instance(&self, source_instance_id: &str) -> usize {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        let before = guard.len();
        guard.retain(|_, sub| {
            let matches_scope =
                matches!(&sub.scope, SubscriptionScope::SourceInstance(id) if id == source_instance_id);
            let matches_owner =
                sub.owner.source_instance_id.as_deref() == Some(source_instance_id);
            !(matches_scope || matches_owner)
        });
        before - guard.len()
    }

    /// Automatically removes all subscriptions for a terminated session.
    pub fn cleanup_session(&self, session_id: &str) -> usize {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        let before = guard.len();
        guard.retain(|_, sub| {
            let matches_scope = matches!(&sub.scope, SubscriptionScope::Session(id) if id == session_id);
            let matches_owner = sub.owner.session_id.as_deref() == Some(session_id);
            !(matches_scope || matches_owner)
        });
        before - guard.len()
    }

    /// Removes all subscriptions matching an arbitrary scope.
    pub fn cleanup_scope(&self, scope: &SubscriptionScope) -> usize {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        let before = guard.len();
        guard.retain(|_, sub| &sub.scope != scope);
        before - guard.len()
    }

    /// Cleans up extension subscriptions when event permission is revoked.
    pub fn on_permission_revoked(&self, extension_id: &str, capability: &str) -> usize {
        if capability == "events.subscribe" || capability == "*" {
            self.cleanup_extension(extension_id)
        } else {
            0
        }
    }

    /// Returns all active subscriptions that match the given `event` (including target & filter).
    pub fn matching_subscriptions(&self, event: &UeeEvent<Value>) -> Vec<EventSubscription> {
        let guard = self.subscriptions.read().expect("subscriptions lock poisoned");
        guard
            .values()
            .filter(|sub| sub.active && subscription_matches_event(sub, event))
            .cloned()
            .collect()
    }

    /// Marks a `once` subscription as inactive/removed after delivery.
    pub fn mark_delivered(&self, subscription_id: &str) {
        let mut guard = self.subscriptions.write().expect("subscriptions lock poisoned");
        if let Some(sub) = guard.get(subscription_id) {
            if sub.once {
                guard.remove(subscription_id);
            }
        }
    }

    pub fn list(&self) -> Vec<EventSubscription> {
        self.subscriptions
            .read()
            .expect("subscriptions lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub fn count(&self) -> usize {
        self.subscriptions
            .read()
            .expect("subscriptions lock poisoned")
            .len()
    }
}

fn subscription_matches_event(sub: &EventSubscription, event: &UeeEvent<Value>) -> bool {
    if !pattern_matches(&sub.event_type, &event.event_type) {
        return false;
    }

    // Target scoping: if event specifies a target extension or source instance, only matching owners receive it.
    if let Some(target) = &event.target {
        if let Some(target_ext) = &target.extension_id {
            if sub.owner.extension_id.as_deref() != Some(target_ext.as_str()) {
                return false;
            }
        }
        if let Some(target_inst) = &target.source_instance_id {
            if sub.owner.source_instance_id.as_deref() != Some(target_inst.as_str()) {
                return false;
            }
        }
    }

    if let Some(filter) = &sub.filter {
        if !filter.matches(event) {
            return false;
        }
    }

    true
}

fn pattern_matches(pattern: &str, event_type: &str) -> bool {
    if pattern == "*" || pattern == event_type {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return event_type.starts_with(prefix)
            && event_type.as_bytes().get(prefix.len()) == Some(&b'.');
    }
    false
}
