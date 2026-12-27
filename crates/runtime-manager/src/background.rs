//! Background task scheduling with overlap control (ADR-016 §9).

use crate::cancellation::CancellationManager;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::task::JoinHandle;

/// Scheduling modes supported by `BackgroundTaskManager` (ADR-016 §9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleMode {
    OneShot,
    FixedDelay(Duration),
    FixedRate(Duration),
}

/// Overlap handling policy for periodic tasks (ADR-016 §9.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlapPolicy {
    Skip,
    Queue,
    Coalesce,
}

impl Default for OverlapPolicy {
    fn default() -> Self {
        Self::Skip
    }
}

/// Specification for a managed background task.
#[derive(Debug, Clone)]
pub struct BackgroundTaskSpec {
    pub task_id: String,
    pub extension_id: String,
    pub name: String,
    pub mode: ScheduleMode,
    pub overlap_policy: OverlapPolicy,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTaskStats {
    pub runs: u64,
    pub skipped_overlaps: u64,
}

struct ManagedBackgroundTask {
    extension_id: String,
    handle: JoinHandle<()>,
    runs: Arc<AtomicU64>,
    skipped_overlaps: Arc<AtomicU64>,
}

pub type BackgroundWorkFn =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Manages tracked background tasks with cancellation and overlap control.
pub struct BackgroundTaskManager {
    cancellation: Arc<CancellationManager>,
    tasks: RwLock<HashMap<String, ManagedBackgroundTask>>,
}

impl BackgroundTaskManager {
    pub fn new(cancellation: Arc<CancellationManager>) -> Self {
        Self {
            cancellation,
            tasks: RwLock::new(HashMap::new()),
        }
    }

    /// Schedules a background task and tracks its `JoinHandle` and cancellation token.
    pub fn schedule(&self, spec: BackgroundTaskSpec, work: BackgroundWorkFn) {
        let token = self
            .cancellation
            .register_task(spec.task_id.clone(), spec.extension_id.clone(), None);
        let runs = Arc::new(AtomicU64::new(0));
        let skipped_overlaps = Arc::new(AtomicU64::new(0));
        let runs_c = runs.clone();
        let skips_c = skipped_overlaps.clone();
        let is_running = Arc::new(AtomicBool::new(false));
        let task_id = spec.task_id.clone();
        let cancel_mgr = self.cancellation.clone();

        let handle = tokio::spawn(async move {
            match spec.mode {
                ScheduleMode::OneShot => {
                    if !token.is_cancelled() {
                        runs_c.fetch_add(1, Ordering::Relaxed);
                        work().await;
                    }
                }
                ScheduleMode::FixedDelay(delay) => {
                    while !token.is_cancelled() {
                        runs_c.fetch_add(1, Ordering::Relaxed);
                        work().await;
                        tokio::select! {
                            _ = token.cancelled() => break,
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                }
                ScheduleMode::FixedRate(interval_dur) => {
                    let mut ticker = tokio::time::interval(interval_dur);
                    let mut pending_coalesce = false;
                    loop {
                        tokio::select! {
                            _ = token.cancelled() => break,
                            _ = ticker.tick() => {
                                if is_running.load(Ordering::Acquire) {
                                    match spec.overlap_policy {
                                        OverlapPolicy::Skip => {
                                            skips_c.fetch_add(1, Ordering::Relaxed);
                                            continue;
                                        }
                                        OverlapPolicy::Coalesce => {
                                            if pending_coalesce {
                                                skips_c.fetch_add(1, Ordering::Relaxed);
                                            }
                                            pending_coalesce = true;
                                            continue;
                                        }
                                        OverlapPolicy::Queue => {}
                                    }
                                }
                                is_running.store(true, Ordering::Release);
                                runs_c.fetch_add(1, Ordering::Relaxed);
                                let work_fut = work();
                                let is_running_inner = is_running.clone();
                                tokio::spawn(async move {
                                    work_fut.await;
                                    is_running_inner.store(false, Ordering::Release);
                                });
                            }
                        }
                    }
                }
            }
            cancel_mgr.unregister_task(&task_id);
        });

        self.tasks
            .write()
            .expect("background tasks lock poisoned")
            .insert(
                spec.task_id,
                ManagedBackgroundTask {
                    extension_id: spec.extension_id,
                    handle,
                    runs,
                    skipped_overlaps,
                },
            );
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        let cancelled = self.cancellation.cancel_task(task_id);
        if let Some(entry) = self
            .tasks
            .write()
            .expect("background tasks lock poisoned")
            .remove(task_id)
        {
            entry.handle.abort();
            return true;
        }
        cancelled
    }

    pub fn cancel_for_extension(&self, extension_id: &str) -> usize {
        self.cancellation.cancel_extension(extension_id);
        let mut guard = self.tasks.write().expect("background tasks lock poisoned");
        let ids: Vec<String> = guard
            .iter()
            .filter(|(_, t)| t.extension_id == extension_id)
            .map(|(id, _)| id.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(entry) = guard.remove(&id) {
                entry.handle.abort();
            }
        }
        count
    }

    pub fn stats(&self, task_id: &str) -> Option<BackgroundTaskStats> {
        self.tasks
            .read()
            .expect("background tasks lock poisoned")
            .get(task_id)
            .map(|t| BackgroundTaskStats {
                runs: t.runs.load(Ordering::Relaxed),
                skipped_overlaps: t.skipped_overlaps.load(Ordering::Relaxed),
            })
    }

    pub fn active_count(&self) -> usize {
        self.tasks
            .read()
            .expect("background tasks lock poisoned")
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn background_fixed_rate_skips_overlapping_executions() {
        let cancel = Arc::new(CancellationManager::new());
        let bg = BackgroundTaskManager::new(cancel);
        bg.schedule(
            BackgroundTaskSpec {
                task_id: "bg-1".into(),
                extension_id: "ext.a".into(),
                name: "refresh".into(),
                mode: ScheduleMode::FixedRate(Duration::from_millis(15)),
                overlap_policy: OverlapPolicy::Skip,
            },
            Arc::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                })
            }),
        );

        tokio::time::sleep(Duration::from_millis(70)).await;
        let stats = bg.stats("bg-1").unwrap();
        assert_eq!(stats.runs, 1);
        assert!(stats.skipped_overlaps >= 1);
        assert!(bg.cancel("bg-1"));
    }
}
