//! Event Dispatcher coordinating policy, journal, internal bus, subscriptions, and host bridges (ADR-018 Section 3).

use crate::bridge::HostEventBridge;
use crate::bus::InternalEventBus;
use crate::events::{DeliveryMode, UeeEvent};
use crate::journal::PersistentEventJournal;
use crate::policy::{EventPolicyManager, EventPublisherKind};
use crate::subscription::{EventFilter, EventSubscription, EventSubscriptionManager, SubscriptionOwner, SubscriptionScope};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;
use uee_core::UeeError;
use uee_permissions::PermissionStore;

/// Summary returned after dispatching an event.
#[derive(Debug, Clone)]
pub struct DispatchOutcome {
    pub event_id: String,
    pub sequence: Option<u64>,
    pub bus_receivers: usize,
    pub delivered_subscribers: usize,
    pub dropped_subscribers: usize,
    pub forwarded_bridges: usize,
}

/// Coordinates event validation, redaction, persistence, bus publication, and subscriber delivery.
pub struct EventDispatcher {
    bus: Arc<InternalEventBus>,
    subscriptions: Arc<EventSubscriptionManager>,
    policy: Arc<EventPolicyManager>,
    journal: Option<Arc<dyn PersistentEventJournal>>,
    permissions: Option<Arc<PermissionStore>>,
    bridges: RwLock<Vec<Arc<dyn HostEventBridge>>>,
    subscriber_queues: RwLock<HashMap<String, mpsc::Sender<UeeEvent<Value>>>>,
    subscriber_queue_capacity: usize,
    dropped_ephemeral_count: AtomicU64,
}

impl EventDispatcher {
    pub fn new(
        bus: Arc<InternalEventBus>,
        subscriptions: Arc<EventSubscriptionManager>,
        policy: Arc<EventPolicyManager>,
    ) -> Self {
        Self {
            bus,
            subscriptions,
            policy,
            journal: None,
            permissions: None,
            bridges: RwLock::new(Vec::new()),
            subscriber_queues: RwLock::new(HashMap::new()),
            subscriber_queue_capacity: 64,
            dropped_ephemeral_count: AtomicU64::new(0),
        }
    }

    pub fn with_journal(mut self, journal: Arc<dyn PersistentEventJournal>) -> Self {
        self.journal = Some(journal);
        self
    }

    pub fn with_permissions(mut self, permissions: Arc<PermissionStore>) -> Self {
        self.permissions = Some(permissions);
        self
    }

    pub fn with_subscriber_queue_capacity(mut self, capacity: usize) -> Self {
        self.subscriber_queue_capacity = capacity.max(1);
        self
    }

    pub fn register_bridge(&self, bridge: Arc<dyn HostEventBridge>) {
        self.bridges
            .write()
            .expect("bridges lock poisoned")
            .push(bridge);
    }

    pub fn bus(&self) -> &Arc<InternalEventBus> {
        &self.bus
    }

    pub fn subscriptions(&self) -> &Arc<EventSubscriptionManager> {
        &self.subscriptions
    }

    pub fn dropped_ephemeral_count(&self) -> u64 {
        self.dropped_ephemeral_count.load(Ordering::Relaxed)
    }

    /// Subscribes and returns both the subscription metadata and a bounded receiver channel.
    pub fn subscribe(
        &self,
        event_type: impl Into<String>,
        scope: SubscriptionScope,
        owner: SubscriptionOwner,
        filter: Option<EventFilter>,
        delivery_mode: DeliveryMode,
        once: bool,
    ) -> Result<(EventSubscription, mpsc::Receiver<UeeEvent<Value>>), UeeError> {
        let event_type = event_type.into();
        self.policy
            .authorize_subscribe(&owner, &event_type, self.permissions.as_deref())?;

        let sub = self.subscriptions.subscribe(
            event_type,
            scope,
            owner,
            filter,
            delivery_mode,
            once,
        )?;
        let (tx, rx) = mpsc::channel(self.subscriber_queue_capacity);
        self.subscriber_queues
            .write()
            .expect("subscriber queues lock poisoned")
            .insert(sub.subscription_id.clone(), tx);

        Ok((sub, rx))
    }

    /// Unsubscribes and drops the subscriber's bounded queue.
    pub fn unsubscribe(&self, subscription_id: &str) -> bool {
        self.subscriber_queues
            .write()
            .expect("subscriber queues lock poisoned")
            .remove(subscription_id);
        self.subscriptions.unsubscribe(subscription_id)
    }

    /// Cleans up all subscriptions and queues for an unloaded extension.
    pub fn cleanup_extension(&self, extension_id: &str) -> usize {
        let removed = self.subscriptions.cleanup_extension(extension_id);
        self.prune_dead_queues();
        removed
    }

    /// Cleans up all subscriptions and queues for a disposed source instance.
    pub fn cleanup_source_instance(&self, source_instance_id: &str) -> usize {
        let removed = self.subscriptions.cleanup_source_instance(source_instance_id);
        self.prune_dead_queues();
        removed
    }

    fn prune_dead_queues(&self) {
        let active_ids: std::collections::HashSet<String> = self
            .subscriptions
            .list()
            .into_iter()
            .map(|s| s.subscription_id)
            .collect();
        self.subscriber_queues
            .write()
            .expect("subscriber queues lock poisoned")
            .retain(|id, _| active_ids.contains(id));
    }

    /// Validates, redacts, optionally persists, and dispatches an event.
    pub async fn dispatch(
        &self,
        publisher: &EventPublisherKind,
        mut event: UeeEvent<Value>,
    ) -> Result<DispatchOutcome, UeeError> {
        self.policy.authorize_publish(publisher, &event)?;
        event.payload = EventPolicyManager::redact_payload(&event.payload);

        let sequence = if event.delivery.mode == DeliveryMode::Persistent {
            if let Some(journal) = &self.journal {
                let seq = journal.append(event.clone(), None).await?;
                event.delivery.sequence = Some(seq);
                Some(seq)
            } else {
                None
            }
        } else {
            None
        };

        let bus_receivers = self.bus.publish(event.clone());

        let matched = self.subscriptions.matching_subscriptions(&event);
        let mut delivered_subscribers = 0usize;
        let mut dropped_subscribers = 0usize;

        for sub in matched {
            let sender = {
                let queues = self
                    .subscriber_queues
                    .read()
                    .expect("subscriber queues lock poisoned");
                queues.get(&sub.subscription_id).cloned()
            };
            if let Some(tx) = sender {
                // Never block the dispatcher on a slow subscriber.
                match tx.try_send(event.clone()) {
                    Ok(()) => {
                        delivered_subscribers += 1;
                        self.subscriptions.mark_delivered(&sub.subscription_id);
                        if sub.once {
                            self.subscriber_queues
                                .write()
                                .expect("subscriber queues lock poisoned")
                                .remove(&sub.subscription_id);
                        }
                    }
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        dropped_subscribers += 1;
                        if event.delivery.mode == DeliveryMode::Ephemeral {
                            self.dropped_ephemeral_count.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        self.unsubscribe(&sub.subscription_id);
                    }
                }
            }
        }

        let bridges = self
            .bridges
            .read()
            .expect("bridges lock poisoned")
            .clone();
        let mut forwarded_bridges = 0usize;
        for bridge in bridges {
            let cats = bridge.accepted_categories();
            if cats.is_empty() || cats.iter().any(|c| c == event.domain()) {
                if bridge.forward_event(&event).await.is_ok() {
                    forwarded_bridges += 1;
                }
            }
        }

        Ok(DispatchOutcome {
            event_id: event.event_id,
            sequence,
            bus_receivers,
            delivered_subscribers,
            dropped_subscribers,
            forwarded_bridges,
        })
    }
}
