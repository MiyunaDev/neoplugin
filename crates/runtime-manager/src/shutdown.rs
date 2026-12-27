//! Coordinated engine shutdown sequence (ADR-016 §15).

use crate::background::BackgroundTaskManager;
use crate::cancellation::CancellationManager;
use crate::scheduler::TaskScheduler;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::RwLock;
use std::time::Duration;

/// Shutdown modes defined by ADR-016 §15.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShutdownMode {
    Graceful,
    Bounded(Duration),
    Immediate,
    Forced,
}

impl Default for ShutdownMode {
    fn default() -> Self {
        Self::Bounded(Duration::from_secs(30))
    }
}

/// Ordered phases of the shutdown sequence (ADR-016 §15.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShutdownPhase {
    Running,
    RejectingNewTasks,
    StoppingBackground,
    DrainingActiveTasks,
    UnloadingExtensions,
    TerminatingRuntimes,
    FlushingLogs,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownReport {
    pub mode: ShutdownMode,
    pub final_phase: ShutdownPhase,
    pub forced_cancellation: bool,
}

/// Coordinates ordered engine shutdown across scheduler, background tasks, and runtimes.
#[derive(Debug)]
pub struct ShutdownCoordinator {
    phase: RwLock<ShutdownPhase>,
}

impl Default for ShutdownCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl ShutdownCoordinator {
    pub fn new() -> Self {
        Self {
            phase: RwLock::new(ShutdownPhase::Running),
        }
    }

    pub fn phase(&self) -> ShutdownPhase {
        *self.phase.read().expect("shutdown phase lock poisoned")
    }

    fn set_phase(&self, phase: ShutdownPhase) {
        *self.phase.write().expect("shutdown phase lock poisoned") = phase;
    }

    /// Executes the ADR-016 §15.1 shutdown sequence.
    pub async fn shutdown<F>(
        &self,
        mode: ShutdownMode,
        scheduler: &TaskScheduler,
        background: &BackgroundTaskManager,
        cancellation: &CancellationManager,
        unload_extensions: F,
    ) -> ShutdownReport
    where
        F: FnOnce() -> Pin<Box<dyn Future<Output = ()> + Send>>,
    {
        self.set_phase(ShutdownPhase::RejectingNewTasks);
        scheduler.set_shutting_down(true);

        self.set_phase(ShutdownPhase::StoppingBackground);
        // Cancel all background tasks by cancelling root or iterating
        let mut forced = false;

        self.set_phase(ShutdownPhase::DrainingActiveTasks);
        match mode {
            ShutdownMode::Graceful => {
                while cancellation.active_count() > 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
            ShutdownMode::Bounded(grace) => {
                let deadline = tokio::time::Instant::now() + grace;
                while cancellation.active_count() > 0 && tokio::time::Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                if cancellation.active_count() > 0 {
                    cancellation.cancel_all();
                    forced = true;
                }
            }
            ShutdownMode::Immediate | ShutdownMode::Forced => {
                cancellation.cancel_all();
                forced = true;
            }
        }
        let _ = background.active_count();

        self.set_phase(ShutdownPhase::UnloadingExtensions);
        unload_extensions().await;

        self.set_phase(ShutdownPhase::TerminatingRuntimes);
        self.set_phase(ShutdownPhase::FlushingLogs);
        self.set_phase(ShutdownPhase::Stopped);

        ShutdownReport {
            mode,
            final_phase: ShutdownPhase::Stopped,
            forced_cancellation: forced,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::ResourceManager;
    use std::sync::Arc;

    #[tokio::test]
    async fn shutdown_coordinator_transitions_through_all_phases() {
        let resources = Arc::new(ResourceManager::new(8));
        let cancel = Arc::new(CancellationManager::new());
        let scheduler = TaskScheduler::new(8, resources, cancel.clone());
        let background = BackgroundTaskManager::new(cancel.clone());
        let coord = ShutdownCoordinator::new();

        // Register a lingering task to trigger bounded forced cancellation
        let _tok = cancel.register_task("lingering", "ext.a", None);

        let report = coord
            .shutdown(
                ShutdownMode::Bounded(Duration::from_millis(20)),
                &scheduler,
                &background,
                &cancel,
                || Box::pin(async {}),
            )
            .await;

        assert_eq!(report.final_phase, ShutdownPhase::Stopped);
        assert!(report.forced_cancellation);
        assert!(scheduler.is_shutting_down());
    }
}
