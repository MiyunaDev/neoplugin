//! Per-domain bounded Tokio Internal Event Bus (ADR-018 Section 6).

use crate::events::UeeEvent;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use tokio::sync::broadcast;

/// Metrics tracked by `InternalEventBus`.
#[derive(Debug, Default)]
pub struct EventBusMetrics {
    pub total_published: AtomicU64,
    pub total_no_subscribers: AtomicU64,
}

/// Asynchronous internal event bus with per-domain bounded Tokio broadcast channels.
///
/// Each event domain (e.g. `"engine"`, `"extension"`, `"download"`, `"network"`)
/// owns its own bounded `broadcast::Sender` so a single global channel never
/// becomes a bottleneck or causes cross-domain backpressure interference.
pub struct InternalEventBus {
    channel_capacity: usize,
    domains: RwLock<HashMap<String, broadcast::Sender<UeeEvent<Value>>>>,
    metrics: EventBusMetrics,
}

impl Default for InternalEventBus {
    fn default() -> Self {
        Self::new(256)
    }
}

impl InternalEventBus {
    pub fn new(channel_capacity: usize) -> Self {
        Self {
            channel_capacity: channel_capacity.max(16),
            domains: RwLock::new(HashMap::new()),
            metrics: EventBusMetrics::default(),
        }
    }

    fn get_or_create_sender(&self, domain: &str) -> broadcast::Sender<UeeEvent<Value>> {
        {
            let guard = self.domains.read().expect("bus domains lock poisoned");
            if let Some(tx) = guard.get(domain) {
                return tx.clone();
            }
        }
        let mut guard = self.domains.write().expect("bus domains lock poisoned");
        guard
            .entry(domain.to_string())
            .or_insert_with(|| broadcast::channel(self.channel_capacity).0)
            .clone()
    }

    /// Subscribes directly to a specific event domain channel.
    pub fn subscribe_domain(&self, domain: &str) -> broadcast::Receiver<UeeEvent<Value>> {
        self.get_or_create_sender(domain).subscribe()
    }

    /// Publishes an event onto its domain-specific channel.
    ///
    /// Returns the number of active receivers on that domain channel.
    pub fn publish(&self, event: UeeEvent<Value>) -> usize {
        self.metrics.total_published.fetch_add(1, Ordering::Relaxed);
        let sender = self.get_or_create_sender(event.domain());
        match sender.send(event) {
            Ok(receivers) => receivers,
            Err(_) => {
                self.metrics
                    .total_no_subscribers
                    .fetch_add(1, Ordering::Relaxed);
                0
            }
        }
    }

    /// Lists all domains that currently have an initialized channel.
    pub fn active_domains(&self) -> Vec<String> {
        self.domains
            .read()
            .expect("bus domains lock poisoned")
            .keys()
            .cloned()
            .collect()
    }

    pub fn total_published(&self) -> u64 {
        self.metrics.total_published.load(Ordering::Relaxed)
    }
}
