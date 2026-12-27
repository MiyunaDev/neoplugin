//! Categorized timeouts and hierarchical cancellation propagation (ADR-016 §10).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::sync::RwLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Categorized timeout stages (ADR-016 §10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TimeoutCategory {
    Queue,
    Initialization,
    Invocation,
    Http,
    Background,
    Shutdown,
}

#[derive(Debug, Clone)]
struct TaskCancellationEntry {
    extension_id: String,
    token: CancellationToken,
}

/// Manages task cancellation tokens with parent-child and per-extension propagation.
#[derive(Debug, Default)]
pub struct CancellationManager {
    root: CancellationToken,
    tasks: RwLock<HashMap<String, TaskCancellationEntry>>,
}

impl CancellationManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a task token linked to `root` or to an existing `parent_task_id` if present.
    pub fn register_task(
        &self,
        task_id: impl Into<String>,
        extension_id: impl Into<String>,
        parent_task_id: Option<&str>,
    ) -> CancellationToken {
        let task_id = task_id.into();
        let extension_id = extension_id.into();
        let guard = self.tasks.read().expect("cancellation tasks lock poisoned");
        let parent_token = parent_task_id
            .and_then(|pid| guard.get(pid).map(|e| e.token.clone()))
            .unwrap_or_else(|| self.root.clone());
        drop(guard);

        let child = parent_token.child_token();
        self.tasks
            .write()
            .expect("cancellation tasks lock poisoned")
            .insert(
                task_id,
                TaskCancellationEntry {
                    extension_id,
                    token: child.clone(),
                },
            );
        child
    }

    /// Removes a completed task from tracking.
    pub fn unregister_task(&self, task_id: &str) {
        self.tasks
            .write()
            .expect("cancellation tasks lock poisoned")
            .remove(task_id);
    }

    /// Cancels a single task (and any child tasks derived from its token).
    pub fn cancel_task(&self, task_id: &str) -> bool {
        let guard = self.tasks.read().expect("cancellation tasks lock poisoned");
        if let Some(entry) = guard.get(task_id) {
            entry.token.cancel();
            true
        } else {
            false
        }
    }

    /// Cancels all active tasks belonging to `extension_id`.
    pub fn cancel_extension(&self, extension_id: &str) -> usize {
        let guard = self.tasks.read().expect("cancellation tasks lock poisoned");
        let mut count = 0;
        for entry in guard.values() {
            if entry.extension_id == extension_id {
                entry.token.cancel();
                count += 1;
            }
        }
        count
    }

    /// Cancels all tasks globally (used during engine shutdown).
    pub fn cancel_all(&self) {
        self.root.cancel();
    }

    pub fn active_count(&self) -> usize {
        self.tasks
            .read()
            .expect("cancellation tasks lock poisoned")
            .len()
    }

    /// Executes `fut` under both a `CancellationToken` and a categorized timeout.
    pub async fn run_with_timeout<F, T>(
        category: TimeoutCategory,
        duration: Duration,
        token: &CancellationToken,
        fut: F,
    ) -> Result<T, TimeoutOrCancelled>
    where
        F: Future<Output = T>,
    {
        tokio::select! {
            _ = token.cancelled() => Err(TimeoutOrCancelled::Cancelled),
            res = tokio::time::timeout(duration, fut) => match res {
                Ok(val) => Ok(val),
                Err(_) => Err(TimeoutOrCancelled::Timeout(category)),
            }
        }
    }
}

/// Outcome error when a future is cancelled or times out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutOrCancelled {
    Cancelled,
    Timeout(TimeoutCategory),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn parent_child_cancellation_and_timeout_categories() {
        let mgr = CancellationManager::new();
        let parent = mgr.register_task("parent-1", "ext.a", None);
        let child = mgr.register_task("child-1", "ext.a", Some("parent-1"));

        assert!(!child.is_cancelled());
        assert!(mgr.cancel_task("parent-1"));
        assert!(parent.is_cancelled());
        assert!(child.is_cancelled());

        let t2 = mgr.register_task("task-timeout", "ext.b", None);
        let res = CancellationManager::run_with_timeout(
            TimeoutCategory::Invocation,
            Duration::from_millis(10),
            &t2,
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                42
            },
        )
        .await;
        assert_eq!(res, Err(TimeoutOrCancelled::Timeout(TimeoutCategory::Invocation)));
    }
}
