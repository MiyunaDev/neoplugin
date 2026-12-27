//! Per-extension resource budget accounting and enforcement (ADR-016 §8).

use crate::context::ResourceBudget;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;
use uee_core::UeeError;

/// Resource accounting distinguishing measured vs estimated values (ADR-016 §8.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceUsage {
    pub measured_memory_bytes: Option<u64>,
    pub estimated_memory_bytes: u64,
    pub measured_cpu_ms: Option<u64>,
    pub estimated_cpu_ms: u64,
    pub active_requests: usize,
    pub pending_tasks: usize,
    pub open_connections: usize,
    pub storage_bytes: u64,
    pub temp_storage_bytes: u64,
}

#[derive(Debug, Clone)]
struct ExtensionResourceState {
    budget: ResourceBudget,
    usage: ResourceUsage,
}

/// Enforces per-extension and global resource budgets (ADR-016 §8, §13.2).
#[derive(Debug)]
pub struct ResourceManager {
    global_max_concurrent: usize,
    global_active_requests: RwLock<usize>,
    extensions: RwLock<HashMap<String, ExtensionResourceState>>,
}

impl Default for ResourceManager {
    fn default() -> Self {
        Self::new(32)
    }
}

impl ResourceManager {
    pub fn new(global_max_concurrent: usize) -> Self {
        Self {
            global_max_concurrent: global_max_concurrent.max(1),
            global_active_requests: RwLock::new(0),
            extensions: RwLock::new(HashMap::new()),
        }
    }

    pub fn set_budget(&self, extension_id: impl Into<String>, budget: ResourceBudget) {
        let mut guard = self.extensions.write().expect("resources lock poisoned");
        let entry = guard
            .entry(extension_id.into())
            .or_insert_with(|| ExtensionResourceState {
                budget: budget.clone(),
                usage: ResourceUsage::default(),
            });
        entry.budget = budget;
    }

    pub fn budget(&self, extension_id: &str) -> ResourceBudget {
        self.extensions
            .read()
            .expect("resources lock poisoned")
            .get(extension_id)
            .map(|s| s.budget.clone())
            .unwrap_or_default()
    }

    pub fn usage(&self, extension_id: &str) -> ResourceUsage {
        self.extensions
            .read()
            .expect("resources lock poisoned")
            .get(extension_id)
            .map(|s| s.usage.clone())
            .unwrap_or_default()
    }

    /// Attempts to acquire a request slot against global and per-extension concurrency/memory limits.
    pub fn try_acquire_request(&self, extension_id: &str) -> Result<(), UeeError> {
        let mut global = self
            .global_active_requests
            .write()
            .expect("global active requests lock poisoned");
        if *global >= self.global_max_concurrent {
            return Err(UeeError::QuotaExceeded(format!(
                "Global concurrent request limit ({}) reached",
                self.global_max_concurrent
            )));
        }

        let mut guard = self.extensions.write().expect("resources lock poisoned");
        let state = guard
            .entry(extension_id.to_string())
            .or_insert_with(|| ExtensionResourceState {
                budget: ResourceBudget::default(),
                usage: ResourceUsage::default(),
            });

        let effective_mem = state
            .usage
            .measured_memory_bytes
            .unwrap_or(state.usage.estimated_memory_bytes);
        if effective_mem > state.budget.memory_limit_bytes {
            return Err(UeeError::QuotaExceeded(format!(
                "Extension '{extension_id}' exceeded memory budget ({effective_mem} > {})",
                state.budget.memory_limit_bytes
            )));
        }

        if state.usage.active_requests >= state.budget.max_concurrent_requests {
            return Err(UeeError::QuotaExceeded(format!(
                "Extension '{extension_id}' concurrent request limit ({}) reached",
                state.budget.max_concurrent_requests
            )));
        }

        state.usage.active_requests += 1;
        *global += 1;
        Ok(())
    }

    /// Releases a previously acquired request slot.
    pub fn release_request(&self, extension_id: &str) {
        let mut global = self
            .global_active_requests
            .write()
            .expect("global active requests lock poisoned");
        *global = global.saturating_sub(1);

        let mut guard = self.extensions.write().expect("resources lock poisoned");
        if let Some(state) = guard.get_mut(extension_id) {
            state.usage.active_requests = state.usage.active_requests.saturating_sub(1);
        }
    }

    pub fn record_estimated_memory(&self, extension_id: &str, bytes: u64) {
        let mut guard = self.extensions.write().expect("resources lock poisoned");
        let state = guard
            .entry(extension_id.to_string())
            .or_insert_with(|| ExtensionResourceState {
                budget: ResourceBudget::default(),
                usage: ResourceUsage::default(),
            });
        state.usage.estimated_memory_bytes = bytes;
    }

    pub fn record_measured_memory(&self, extension_id: &str, bytes: u64) {
        let mut guard = self.extensions.write().expect("resources lock poisoned");
        let state = guard
            .entry(extension_id.to_string())
            .or_insert_with(|| ExtensionResourceState {
                budget: ResourceBudget::default(),
                usage: ResourceUsage::default(),
            });
        state.usage.measured_memory_bytes = Some(bytes);
    }

    pub fn global_active_requests(&self) -> usize {
        *self
            .global_active_requests
            .read()
            .expect("global active requests lock poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_manager_enforces_concurrency_and_memory_budgets() {
        let rm = ResourceManager::new(10);
        rm.set_budget(
            "ext.a",
            ResourceBudget {
                max_concurrent_requests: 2,
                memory_limit_bytes: 1024,
                ..ResourceBudget::default()
            },
        );

        rm.try_acquire_request("ext.a").unwrap();
        rm.try_acquire_request("ext.a").unwrap();
        assert!(rm.try_acquire_request("ext.a").is_err());

        rm.release_request("ext.a");
        rm.record_measured_memory("ext.a", 2048);
        assert!(rm.try_acquire_request("ext.a").is_err());
    }
}
