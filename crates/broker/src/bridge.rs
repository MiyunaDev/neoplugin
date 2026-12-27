//! Host Application Event Bridge adapter trait (ADR-018 Section 15).

use crate::events::UeeEvent;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::RwLock;
use uee_core::UeeError;

/// Adapter trait implemented by host platforms (Kotlin, Swift, Dart, Electron, Node, WebSocket)
/// to receive filtered UEE events without exposing internal Rust bus channels.
#[async_trait]
pub trait HostEventBridge: Send + Sync {
    /// Unique identifier for this bridge adapter.
    fn bridge_id(&self) -> &str;

    /// Event categories (domains) this host bridge wants to receive.
    /// An empty slice indicates all non-internal categories are accepted.
    fn accepted_categories(&self) -> Vec<String> {
        Vec::new()
    }

    /// Forwards a sanitized event to the host application.
    async fn forward_event(&self, event: &UeeEvent<Value>) -> Result<(), UeeError>;
}

/// In-memory `HostEventBridge` useful for embedded hosts and testing.
pub struct InMemoryHostEventBridge {
    id: String,
    categories: Vec<String>,
    events: RwLock<Vec<UeeEvent<Value>>>,
}

impl InMemoryHostEventBridge {
    pub fn new(id: impl Into<String>, categories: Vec<String>) -> Self {
        Self {
            id: id.into(),
            categories,
            events: RwLock::new(Vec::new()),
        }
    }

    pub fn received_events(&self) -> Vec<UeeEvent<Value>> {
        self.events
            .read()
            .expect("bridge events lock poisoned")
            .clone()
    }
}

#[async_trait]
impl HostEventBridge for InMemoryHostEventBridge {
    fn bridge_id(&self) -> &str {
        &self.id
    }

    fn accepted_categories(&self) -> Vec<String> {
        self.categories.clone()
    }

    async fn forward_event(&self, event: &UeeEvent<Value>) -> Result<(), UeeError> {
        self.events
            .write()
            .expect("bridge events lock poisoned")
            .push(event.clone());
        Ok(())
    }
}
