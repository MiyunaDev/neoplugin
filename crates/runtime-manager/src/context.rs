//! Execution context, priority, and resource budget definitions (ADR-016 §4, §5.3, §8.2).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uee_core::TraceContext;

/// Task priority levels (ADR-016 §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskPriority {
    Maintenance = 0,
    Low = 1,
    Normal = 2,
    High = 3,
    Critical = 4,
}

impl Default for TaskPriority {
    fn default() -> Self {
        Self::Normal
    }
}

/// Per-extension resource budget (ADR-016 §7.2, §8.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBudget {
    pub memory_limit_bytes: u64,
    pub cpu_time_limit_ms: u64,
    pub execution_timeout_ms: u64,
    pub max_concurrent_requests: usize,
    pub max_pending_tasks: usize,
    pub max_network_concurrency: usize,
    pub storage_quota_bytes: u64,
    pub temp_storage_quota_bytes: u64,
}

impl Default for ResourceBudget {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 128 * 1024 * 1024,
            cpu_time_limit_ms: 30_000,
            execution_timeout_ms: 30_000,
            max_concurrent_requests: 5,
            max_pending_tasks: 100,
            max_network_concurrency: 8,
            storage_quota_bytes: 64 * 1024 * 1024,
            temp_storage_quota_bytes: 32 * 1024 * 1024,
        }
    }
}

/// Full execution context bound to a single invocation (ADR-016 §4).
#[derive(Debug, Clone)]
pub struct ExecutionContext {
    pub engine_instance_id: String,
    pub extension_id: String,
    pub source_id: Option<String>,
    pub source_instance_id: Option<String>,
    pub request_id: String,
    pub task_id: String,
    pub runtime_id: Option<String>,
    pub parent_task_id: Option<String>,
    pub trace_context: TraceContext,
    pub resource_budget: ResourceBudget,
    pub cancellation_token: CancellationToken,
    pub deadline: Option<Instant>,
    pub priority: TaskPriority,
    pub config_snapshot: Value,
}

impl ExecutionContext {
    pub fn new(
        engine_instance_id: impl Into<String>,
        extension_id: impl Into<String>,
        request_id: impl Into<String>,
        task_id: impl Into<String>,
    ) -> Self {
        let req_id = request_id.into();
        let trace_context = TraceContext::new_root(Some(req_id.clone()));
        Self {
            engine_instance_id: engine_instance_id.into(),
            extension_id: extension_id.into(),
            source_id: None,
            source_instance_id: None,
            request_id: req_id,
            task_id: task_id.into(),
            runtime_id: None,
            parent_task_id: None,
            trace_context,
            resource_budget: ResourceBudget::default(),
            cancellation_token: CancellationToken::new(),
            deadline: None,
            priority: TaskPriority::Normal,
            config_snapshot: Value::Null,
        }
    }

    pub fn with_source_instance(
        mut self,
        source_id: impl Into<String>,
        source_instance_id: impl Into<String>,
    ) -> Self {
        self.source_id = Some(source_id.into());
        self.source_instance_id = Some(source_instance_id.into());
        self
    }

    pub fn with_deadline(mut self, timeout: Duration) -> Self {
        self.deadline = Some(Instant::now() + timeout);
        self
    }

    pub fn with_priority(mut self, priority: TaskPriority) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_budget(mut self, budget: ResourceBudget) -> Self {
        self.resource_budget = budget;
        self
    }

    pub fn with_config_snapshot(mut self, config: Value) -> Self {
        self.config_snapshot = config;
        self
    }

    pub fn with_cancellation_token(mut self, token: CancellationToken) -> Self {
        self.cancellation_token = token;
        self
    }

    pub fn is_expired(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation_token.is_cancelled()
    }
}
