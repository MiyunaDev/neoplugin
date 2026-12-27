//! Priority-aware TaskScheduler, bounded ExecutionQueue, and opt-in deduplication (ADR-016 §5-6).

use crate::cancellation::{CancellationManager, TimeoutCategory, TimeoutOrCancelled};
use crate::context::{ExecutionContext, TaskPriority};
use crate::resources::ResourceManager;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BinaryHeap, HashMap};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::{broadcast, Semaphore};
use uee_core::UeeError;

/// Logical queue categories (ADR-016 §6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogicalQueue {
    Interactive,
    Content,
    Auth,
    Background,
    Dependency,
    Maintenance,
}

/// Task categories mapped to logical queues (ADR-016 §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    Interactive,
    ContentRetrieval,
    Authentication,
    Background,
    Dependency,
    Lifecycle,
    Maintenance,
    Diagnostic,
}

impl TaskType {
    pub fn logical_queue(self) -> LogicalQueue {
        match self {
            Self::Interactive | Self::Diagnostic => LogicalQueue::Interactive,
            Self::ContentRetrieval => LogicalQueue::Content,
            Self::Authentication => LogicalQueue::Auth,
            Self::Background => LogicalQueue::Background,
            Self::Dependency => LogicalQueue::Dependency,
            Self::Lifecycle | Self::Maintenance => LogicalQueue::Maintenance,
        }
    }
}

/// Per-queue capacity and timeout policy (ADR-016 §6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuePolicy {
    pub max_pending_tasks: usize,
    pub queue_wait_timeout: Duration,
    pub allow_deduplication: bool,
}

impl Default for QueuePolicy {
    fn default() -> Self {
        Self {
            max_pending_tasks: 100,
            queue_wait_timeout: Duration::from_secs(60),
            allow_deduplication: false,
        }
    }
}

/// Key for opt-in read-only request deduplication (ADR-016 §6.3).
/// Never merges requests from different source instances or auth contexts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeduplicationKey {
    pub extension_id: String,
    pub source_instance_id: Option<String>,
    pub operation: String,
    pub params_canonical: String,
    pub auth_context_id: Option<String>,
    pub config_hash: String,
}

#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error("QUEUE_FULL: queue {queue:?} reached capacity {capacity}")]
    QueueFull { queue: LogicalQueue, capacity: usize },

    #[error("Scheduler is shutting down and rejecting new tasks")]
    ShuttingDown,

    #[error("Task cancelled")]
    Cancelled,

    #[error("Task timed out during {0:?}")]
    Timeout(TimeoutCategory),

    #[error("Resource limit exceeded: {0}")]
    ResourceExhausted(String),

    #[error("Task execution failed: {0}")]
    Execution(String),
}

impl From<SchedulerError> for UeeError {
    fn from(err: SchedulerError) -> Self {
        match err {
            SchedulerError::QueueFull { .. } | SchedulerError::ResourceExhausted(_) => {
                UeeError::QuotaExceeded(err.to_string())
            }
            SchedulerError::Timeout(_) => UeeError::Timeout(err.to_string()),
            SchedulerError::Cancelled | SchedulerError::ShuttingDown => {
                UeeError::Validation(err.to_string())
            }
            SchedulerError::Execution(msg) => UeeError::Internal(msg),
        }
    }
}

#[derive(Debug, Clone)]
pub struct QueuedTask {
    pub context: ExecutionContext,
    pub task_type: TaskType,
    pub enqueued_at: Instant,
    pub sequence: u64,
}

impl PartialEq for QueuedTask {
    fn eq(&self, other: &Self) -> bool {
        self.sequence == other.sequence
    }
}
impl Eq for QueuedTask {}

impl PartialOrd for QueuedTask {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueuedTask {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Priority aging: boost effective priority by 1 level per 10s waited.
        let now = Instant::now();
        let self_boost = (now.saturating_duration_since(self.enqueued_at).as_secs() / 10) as u8;
        let other_boost = (now.saturating_duration_since(other.enqueued_at).as_secs() / 10) as u8;
        let self_prio = (self.context.priority as u8).saturating_add(self_boost);
        let other_prio = (other.context.priority as u8).saturating_add(other_boost);

        self_prio
            .cmp(&other_prio)
            .then_with(|| other.sequence.cmp(&self.sequence))
    }
}

/// Bounded priority queue for a single `LogicalQueue` with `QUEUE_FULL` backpressure.
#[derive(Debug)]
pub struct ExecutionQueue {
    queue_kind: LogicalQueue,
    policy: QueuePolicy,
    heap: RwLock<BinaryHeap<QueuedTask>>,
    seq: AtomicU64,
}

impl ExecutionQueue {
    pub fn new(queue_kind: LogicalQueue, policy: QueuePolicy) -> Self {
        Self {
            queue_kind,
            policy,
            heap: RwLock::new(BinaryHeap::new()),
            seq: AtomicU64::new(1),
        }
    }

    pub fn enqueue(
        &self,
        context: ExecutionContext,
        task_type: TaskType,
    ) -> Result<u64, SchedulerError> {
        let mut guard = self.heap.write().expect("execution queue lock poisoned");
        if guard.len() >= self.policy.max_pending_tasks {
            return Err(SchedulerError::QueueFull {
                queue: self.queue_kind,
                capacity: self.policy.max_pending_tasks,
            });
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        guard.push(QueuedTask {
            context,
            task_type,
            enqueued_at: Instant::now(),
            sequence: seq,
        });
        Ok(seq)
    }

    pub fn pop_next(&self) -> Option<QueuedTask> {
        self.heap
            .write()
            .expect("execution queue lock poisoned")
            .pop()
    }

    pub fn len(&self) -> usize {
        self.heap.read().expect("execution queue lock poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn policy(&self) -> &QueuePolicy {
        &self.policy
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerStats {
    pub submitted: u64,
    pub completed: u64,
    pub rejected_queue_full: u64,
    pub deduplicated: u64,
    pub cancelled: u64,
    pub timed_out: u64,
}

type InFlightMap = HashMap<DeduplicationKey, broadcast::Sender<Result<Value, String>>>;

/// Centralized TaskScheduler coordinating logical queues, concurrency, cancellation, and deduplication.
pub struct TaskScheduler {
    queues: HashMap<LogicalQueue, ExecutionQueue>,
    global_semaphore: Arc<Semaphore>,
    resources: Arc<ResourceManager>,
    cancellation: Arc<CancellationManager>,
    in_flight_dedup: RwLock<InFlightMap>,
    shutting_down: AtomicBool,
    stats: RwLock<SchedulerStats>,
}

impl TaskScheduler {
    pub fn new(
        global_max_concurrent: usize,
        resources: Arc<ResourceManager>,
        cancellation: Arc<CancellationManager>,
    ) -> Self {
        Self::with_policies(
            global_max_concurrent,
            HashMap::new(),
            resources,
            cancellation,
        )
    }

    pub fn with_policies(
        global_max_concurrent: usize,
        custom_policies: HashMap<LogicalQueue, QueuePolicy>,
        resources: Arc<ResourceManager>,
        cancellation: Arc<CancellationManager>,
    ) -> Self {
        let mut queues = HashMap::new();
        for kind in [
            LogicalQueue::Interactive,
            LogicalQueue::Content,
            LogicalQueue::Auth,
            LogicalQueue::Background,
            LogicalQueue::Dependency,
            LogicalQueue::Maintenance,
        ] {
            let policy = custom_policies.get(&kind).cloned().unwrap_or_default();
            queues.insert(kind, ExecutionQueue::new(kind, policy));
        }
        Self {
            queues,
            global_semaphore: Arc::new(Semaphore::new(global_max_concurrent.max(1))),
            resources,
            cancellation,
            in_flight_dedup: RwLock::new(HashMap::new()),
            shutting_down: AtomicBool::new(false),
            stats: RwLock::new(SchedulerStats::default()),
        }
    }

    pub fn set_shutting_down(&self, value: bool) {
        self.shutting_down.store(value, Ordering::SeqCst);
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    pub fn queue(&self, kind: LogicalQueue) -> &ExecutionQueue {
        self.queues
            .get(&kind)
            .expect("all logical queues initialized")
    }

    pub fn stats(&self) -> SchedulerStats {
        self.stats.read().expect("scheduler stats lock poisoned").clone()
    }

    /// Submits and executes a task with queue admission, resource budget checks,
    /// categorized timeout, cancellation, and optional read-only deduplication.
    pub async fn submit<F, Fut>(
        &self,
        ctx: ExecutionContext,
        task_type: TaskType,
        dedup_key: Option<DeduplicationKey>,
        work: F,
    ) -> Result<Value, SchedulerError>
    where
        F: FnOnce(ExecutionContext) -> Fut,
        Fut: Future<Output = Result<Value, String>>,
    {
        if self.is_shutting_down() && ctx.priority < TaskPriority::Critical {
            return Err(SchedulerError::ShuttingDown);
        }

        // Opt-in read-only deduplication check
        if let Some(ref key) = dedup_key {
            let existing_rx = {
                let guard = self
                    .in_flight_dedup
                    .read()
                    .expect("dedup map lock poisoned");
                guard.get(key).map(|tx| tx.subscribe())
            };
            if let Some(mut rx) = existing_rx {
                self.stats
                    .write()
                    .expect("scheduler stats lock poisoned")
                    .deduplicated += 1;
                return match rx.recv().await {
                    Ok(Ok(val)) => Ok(val),
                    Ok(Err(e)) => Err(SchedulerError::Execution(e)),
                    Err(_) => Err(SchedulerError::Cancelled),
                };
            }
        }

        let queue_kind = task_type.logical_queue();
        let queue = self.queue(queue_kind);

        // Enforce queue capacity backpressure (QUEUE_FULL)
        if let Err(err) = queue.enqueue(ctx.clone(), task_type) {
            if matches!(err, SchedulerError::QueueFull { .. }) {
                self.stats
                    .write()
                    .expect("scheduler stats lock poisoned")
                    .rejected_queue_full += 1;
            }
            return Err(err);
        }
        self.stats
            .write()
            .expect("scheduler stats lock poisoned")
            .submitted += 1;

        // Register dedup broadcaster if opted in
        let dedup_tx = dedup_key.as_ref().map(|key| {
            let (tx, _rx) = broadcast::channel(4);
            self.in_flight_dedup
                .write()
                .expect("dedup map lock poisoned")
                .insert(key.clone(), tx.clone());
            tx
        });

        let task_token = self.cancellation.register_task(
            ctx.task_id.clone(),
            ctx.extension_id.clone(),
            ctx.parent_task_id.as_deref(),
        );
        let effective_token = ctx.cancellation_token.child_token();

        let queue_wait_timeout = queue.policy().queue_wait_timeout;
        let permit = tokio::select! {
            _ = task_token.cancelled() => {
                let _ = queue.pop_next();
                self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
                return Err(SchedulerError::Cancelled);
            }
            _ = effective_token.cancelled() => {
                let _ = queue.pop_next();
                self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
                return Err(SchedulerError::Cancelled);
            }
            res = tokio::time::timeout(queue_wait_timeout, self.global_semaphore.acquire()) => {
                let _ = queue.pop_next();
                match res {
                    Ok(Ok(p)) => p,
                    Ok(Err(_)) => {
                        self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
                        return Err(SchedulerError::ShuttingDown);
                    }
                    Err(_) => {
                        self.stats.write().expect("scheduler stats lock poisoned").timed_out += 1;
                        self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
                        return Err(SchedulerError::Timeout(TimeoutCategory::Queue));
                    }
                }
            }
        };

        if let Err(err) = self.resources.try_acquire_request(&ctx.extension_id) {
            drop(permit);
            self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
            return Err(SchedulerError::ResourceExhausted(err.to_string()));
        }

        let exec_timeout = ctx
            .deadline
            .map(|d| d.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|| Duration::from_millis(ctx.resource_budget.execution_timeout_ms));

        let category = match task_type {
            TaskType::Background => TimeoutCategory::Background,
            TaskType::Lifecycle => TimeoutCategory::Initialization,
            _ => TimeoutCategory::Invocation,
        };

        let run_result = CancellationManager::run_with_timeout(
            category,
            exec_timeout,
            &task_token,
            work(ctx.clone()),
        )
        .await;

        self.resources.release_request(&ctx.extension_id);
        drop(permit);

        let final_res = match run_result {
            Ok(Ok(val)) => {
                self.stats
                    .write()
                    .expect("scheduler stats lock poisoned")
                    .completed += 1;
                if let Some(tx) = dedup_tx {
                    let _ = tx.send(Ok(val.clone()));
                }
                Ok(val)
            }
            Ok(Err(err)) => {
                if let Some(tx) = dedup_tx {
                    let _ = tx.send(Err(err.clone()));
                }
                Err(SchedulerError::Execution(err))
            }
            Err(TimeoutOrCancelled::Cancelled) => {
                self.stats
                    .write()
                    .expect("scheduler stats lock poisoned")
                    .cancelled += 1;
                if let Some(tx) = dedup_tx {
                    let _ = tx.send(Err("cancelled".to_string()));
                }
                Err(SchedulerError::Cancelled)
            }
            Err(TimeoutOrCancelled::Timeout(cat)) => {
                self.stats
                    .write()
                    .expect("scheduler stats lock poisoned")
                    .timed_out += 1;
                if let Some(tx) = dedup_tx {
                    let _ = tx.send(Err(format!("timeout:{cat:?}")));
                }
                Err(SchedulerError::Timeout(cat))
            }
        };

        self.cleanup_task(&ctx.task_id, dedup_key.as_ref());
        final_res
    }

    fn cleanup_task(&self, task_id: &str, dedup_key: Option<&DeduplicationKey>) {
        self.cancellation.unregister_task(task_id);
        if let Some(key) = dedup_key {
            self.in_flight_dedup
                .write()
                .expect("dedup map lock poisoned")
                .remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn execution_queue_enforces_backpressure_and_priority() {
        let queue = ExecutionQueue::new(
            LogicalQueue::Interactive,
            QueuePolicy {
                max_pending_tasks: 2,
                ..QueuePolicy::default()
            },
        );

        let low = ExecutionContext::new("eng-1", "ext.a", "req-1", "t-1")
            .with_priority(TaskPriority::Low);
        let high = ExecutionContext::new("eng-1", "ext.a", "req-2", "t-2")
            .with_priority(TaskPriority::High);
        let extra = ExecutionContext::new("eng-1", "ext.a", "req-3", "t-3");

        queue.enqueue(low, TaskType::Interactive).unwrap();
        queue.enqueue(high, TaskType::Interactive).unwrap();
        let err = queue.enqueue(extra, TaskType::Interactive).unwrap_err();
        assert!(matches!(err, SchedulerError::QueueFull { .. }));

        let first = queue.pop_next().unwrap();
        assert_eq!(first.context.task_id, "t-2");
    }

    #[tokio::test]
    async fn scheduler_deduplicates_identical_readonly_requests() {
        let resources = Arc::new(ResourceManager::new(16));
        let cancel = Arc::new(CancellationManager::new());
        let scheduler = Arc::new(TaskScheduler::new(16, resources, cancel));
        let exec_count = Arc::new(AtomicU64::new(0));

        let key = DeduplicationKey {
            extension_id: "ext.a".into(),
            source_instance_id: Some("inst-1".into()),
            operation: "getMetadata".into(),
            params_canonical: "{}".into(),
            auth_context_id: Some("acct-1".into()),
            config_hash: "cfg1".into(),
        };

        let s1 = scheduler.clone();
        let c1 = exec_count.clone();
        let k1 = key.clone();
        let h1 = tokio::spawn(async move {
            let ctx = ExecutionContext::new("eng-1", "ext.a", "req-1", "t-1");
            s1.submit(ctx, TaskType::Interactive, Some(k1), move |_| async move {
                c1.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                Ok(json!({"title": "Sample"}))
            })
            .await
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        let s2 = scheduler.clone();
        let c2 = exec_count.clone();
        let h2 = tokio::spawn(async move {
            let ctx = ExecutionContext::new("eng-1", "ext.a", "req-2", "t-2");
            s2.submit(ctx, TaskType::Interactive, Some(key), move |_| async move {
                c2.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"title": "Sample"}))
            })
            .await
        });

        let r1 = h1.await.unwrap().unwrap();
        let r2 = h2.await.unwrap().unwrap();
        assert_eq!(r1, json!({"title": "Sample"}));
        assert_eq!(r2, json!({"title": "Sample"}));
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);
        assert_eq!(scheduler.stats().deduplicated, 1);
    }
}
