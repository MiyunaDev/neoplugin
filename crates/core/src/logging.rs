//! Thread-safe extension logging and per-extension ring-buffer storage (ADR-006 §10.4).

use crate::observability::RedactionEngine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Default maximum number of log entries retained per extension.
pub const DEFAULT_LOG_BUFFER_CAPACITY: usize = 500;
/// Default per-extension log rate limit (logs per window).
pub const DEFAULT_LOG_RATE_LIMIT_MAX: usize = 1000;
/// Default per-extension log rate limit window.
pub const DEFAULT_LOG_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(1);

/// Log severity levels for `ExtensionLogger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

/// Single structured log entry captured by `LogBuffer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub timestamp_ms: u64,
    pub level: LogLevel,
    pub extension_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

fn current_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Recursively redacts sensitive keys in a JSON `Value` before logging.
pub fn redact_json_value(value: Value) -> Value {
    RedactionEngine::default().redact_value(value)
}

/// Thread-safe ring-buffer storing log entries partitioned by `extension_id`.
#[derive(Debug)]
pub struct LogBuffer {
    capacity_per_extension: usize,
    entries: RwLock<HashMap<String, VecDeque<LogEntry>>>,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_LOG_BUFFER_CAPACITY)
    }
}

impl LogBuffer {
    /// Creates a new `LogBuffer` retaining up to `capacity_per_extension` entries per extension.
    pub fn new(capacity_per_extension: usize) -> Self {
        Self {
            capacity_per_extension: capacity_per_extension.max(1),
            entries: RwLock::new(HashMap::new()),
        }
    }

    /// Appends a log entry, evicting the oldest entry for that extension when at capacity.
    pub fn push(&self, mut entry: LogEntry) {
        entry.data = entry.data.map(redact_json_value);
        let mut guard = self.entries.write().expect("log buffer lock poisoned");
        let queue = guard
            .entry(entry.extension_id.clone())
            .or_insert_with(|| VecDeque::with_capacity(self.capacity_per_extension));
        if queue.len() >= self.capacity_per_extension {
            queue.pop_front();
        }
        queue.push_back(entry);
    }

    /// Returns all buffered log entries for `extension_id` in chronological order.
    pub fn entries(&self, extension_id: &str) -> Vec<LogEntry> {
        self.entries
            .read()
            .expect("log buffer lock poisoned")
            .get(extension_id)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Returns buffered log entries for `extension_id` at or above `min_level`.
    pub fn entries_by_level(&self, extension_id: &str, min_level: LogLevel) -> Vec<LogEntry> {
        self.entries(extension_id)
            .into_iter()
            .filter(|e| e.level >= min_level)
            .collect()
    }

    /// Clears all buffered log entries for `extension_id`.
    pub fn clear(&self, extension_id: &str) {
        self.entries
            .write()
            .expect("log buffer lock poisoned")
            .remove(extension_id);
    }

    /// Clears all buffered log entries across all extensions.
    pub fn clear_all(&self) {
        self.entries
            .write()
            .expect("log buffer lock poisoned")
            .clear();
    }

    /// Lists all extension IDs that currently have buffered logs.
    pub fn extension_ids(&self) -> Vec<String> {
        self.entries
            .read()
            .expect("log buffer lock poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

#[derive(Debug)]
struct RateLimitState {
    window_start: Instant,
    count_in_window: usize,
    emitted_warning_in_window: bool,
    total_dropped: u64,
}

impl RateLimitState {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            count_in_window: 0,
            emitted_warning_in_window: false,
            total_dropped: 0,
        }
    }
}

/// Host Logger API bound to a specific `extension_id` and optional `request_id` (ADR-006 §10.4, ADR-012 §6).
#[derive(Debug, Clone)]
pub struct ExtensionLogger {
    extension_id: String,
    request_id: Option<String>,
    buffer: Arc<LogBuffer>,
    max_logs_per_window: usize,
    rate_window: Duration,
    rate_state: Arc<Mutex<RateLimitState>>,
}

impl ExtensionLogger {
    /// Creates a new logger writing into the shared `LogBuffer`.
    pub fn new(extension_id: impl Into<String>, buffer: Arc<LogBuffer>) -> Self {
        Self {
            extension_id: extension_id.into(),
            request_id: None,
            buffer,
            max_logs_per_window: DEFAULT_LOG_RATE_LIMIT_MAX,
            rate_window: DEFAULT_LOG_RATE_LIMIT_WINDOW,
            rate_state: Arc::new(Mutex::new(RateLimitState::new())),
        }
    }

    /// Attaches a `request_id` for correlation with `ProtocolEnvelope` and `ExtensionEvent`.
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// Configures per-extension log rate limiting (ADR-012 §6.3).
    pub fn with_rate_limit(mut self, max_logs: usize, window: Duration) -> Self {
        self.max_logs_per_window = max_logs.max(1);
        self.rate_window = window;
        self
    }

    /// Returns the total number of log entries dropped due to rate limiting.
    pub fn rate_limited_count(&self) -> u64 {
        self.rate_state
            .lock()
            .expect("rate limit lock poisoned")
            .total_dropped
    }

    /// Records a log entry at the specified `LogLevel`, enforcing per-extension rate limits.
    pub fn log(&self, level: LogLevel, message: impl Into<String>, data: Option<Value>) {
        let mut emit_rate_limit_warning = false;
        {
            let mut state = self.rate_state.lock().expect("rate limit lock poisoned");
            if state.window_start.elapsed() >= self.rate_window {
                state.window_start = Instant::now();
                state.count_in_window = 0;
                state.emitted_warning_in_window = false;
            }
            if state.count_in_window >= self.max_logs_per_window {
                state.total_dropped += 1;
                if !state.emitted_warning_in_window {
                    state.emitted_warning_in_window = true;
                    emit_rate_limit_warning = true;
                } else {
                    return;
                }
            } else {
                state.count_in_window += 1;
            }
        }

        if emit_rate_limit_warning {
            self.buffer.push(LogEntry {
                timestamp_ms: current_timestamp_ms(),
                level: LogLevel::Warn,
                extension_id: self.extension_id.clone(),
                request_id: self.request_id.clone(),
                message: "logging.rate_limited".to_string(),
                data: Some(json!({
                    "event": "logging.rate_limited",
                    "maxLogsPerWindow": self.max_logs_per_window,
                })),
            });
            return;
        }

        let sanitized_msg = RedactionEngine::default().sanitize_message(&message.into());
        self.buffer.push(LogEntry {
            timestamp_ms: current_timestamp_ms(),
            level,
            extension_id: self.extension_id.clone(),
            request_id: self.request_id.clone(),
            message: sanitized_msg,
            data,
        });
    }

    pub fn trace(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Trace, message, data);
    }

    pub fn debug(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Debug, message, data);
    }

    pub fn info(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Info, message, data);
    }

    pub fn warn(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Warn, message, data);
    }

    pub fn error(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Error, message, data);
    }

    pub fn fatal(&self, message: impl Into<String>, data: Option<Value>) {
        self.log(LogLevel::Fatal, message, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_logger_enforces_rate_limit_and_emits_event() {
        let buffer = Arc::new(LogBuffer::new(100));
        let logger = ExtensionLogger::new("com.example.noisy", buffer.clone())
            .with_rate_limit(3, Duration::from_secs(60));

        for i in 0..10 {
            logger.info(format!("line {i}"), None);
        }

        assert_eq!(logger.rate_limited_count(), 7);
        let entries = buffer.entries("com.example.noisy");
        // 3 allowed + 1 logging.rate_limited warning
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].level, LogLevel::Warn);
        assert_eq!(entries[3].message, "logging.rate_limited");
    }
}
