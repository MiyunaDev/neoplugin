//! Domain-neutral observability infrastructure for UEE (ADR-012).
//!
//! Provides distributed trace context propagation, sensitive data redaction,
//! bounded-cardinality metrics, hash-chained security audit trails,
//! non-blocking diagnostic buffering/exporting, and health monitoring.

use crate::logging::LogLevel;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

const REDACTED: &str = "[REDACTED]";
const DEFAULT_MAX_REDACTION_DEPTH: usize = 32;
const DEFAULT_MAX_MESSAGE_BYTES: usize = 8 * 1024;
const DEFAULT_MAX_FIELDS: usize = 64;

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_hex_id_16() -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ts = now_ms();
    format!("{:08x}{:08x}", (ts & 0xffff_ffff) as u32, (seq & 0xffff_ffff) as u32)
}

fn next_hex_id_32() -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ts = now_ms();
    format!("{:016x}{:016x}", ts, seq)
}

// ============================================================================
// 1. Distributed Tracing (ADR-012 §7, §16.2)
// ============================================================================

/// Distributed trace correlation context propagated across service and runtime boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceContext {
    pub trace_id: String,
    pub span_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_span_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl TraceContext {
    /// Creates a new root trace context with fresh `trace_id` and `span_id`.
    pub fn new_root(request_id: Option<String>) -> Self {
        Self {
            trace_id: next_hex_id_32(),
            span_id: next_hex_id_16(),
            parent_span_id: None,
            request_id,
        }
    }

    /// Creates a child span inheriting `trace_id` and `request_id` with `parent_span_id` set.
    pub fn child_span(&self) -> Self {
        Self {
            trace_id: self.trace_id.clone(),
            span_id: next_hex_id_16(),
            parent_span_id: Some(self.span_id.clone()),
            request_id: self.request_id.clone(),
        }
    }

    /// Formats as a W3C `traceparent` header (`00-<trace_id>-<span_id>-01`) if IDs are valid hex lengths.
    pub fn to_w3c_traceparent(&self) -> Option<String> {
        if self.trace_id.len() == 32 && self.span_id.len() == 16 {
            Some(format!("00-{}-{}-01", self.trace_id, self.span_id))
        } else {
            None
        }
    }

    /// Parses a W3C `traceparent` header (`00-<32hex>-<16hex>-<2hex>`).
    pub fn from_w3c_traceparent(header: &str, request_id: Option<String>) -> Option<Self> {
        let parts: Vec<&str> = header.trim().split('-').collect();
        if parts.len() != 4 {
            return None;
        }
        let (trace_id, parent_span_id) = (parts[1], parts[2]);
        if trace_id.len() != 32
            || parent_span_id.len() != 16
            || !trace_id.chars().all(|c| c.is_ascii_hexdigit())
            || !parent_span_id.chars().all(|c| c.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self {
            trace_id: trace_id.to_ascii_lowercase(),
            span_id: next_hex_id_16(),
            parent_span_id: Some(parent_span_id.to_ascii_lowercase()),
            request_id,
        })
    }

    /// Serializes context into IPC metadata map for cross-process propagation.
    pub fn to_ipc_metadata(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        map.insert("trace_id".to_string(), self.trace_id.clone());
        map.insert("span_id".to_string(), self.span_id.clone());
        if let Some(ref parent) = self.parent_span_id {
            map.insert("parent_span_id".to_string(), parent.clone());
        }
        if let Some(ref req) = self.request_id {
            map.insert("request_id".to_string(), req.clone());
        }
        map
    }

    /// Restores a `TraceContext` from IPC metadata.
    pub fn from_ipc_metadata(meta: &HashMap<String, String>) -> Option<Self> {
        let trace_id = meta.get("trace_id")?.clone();
        let span_id = meta.get("span_id")?.clone();
        Some(Self {
            trace_id,
            span_id,
            parent_span_id: meta.get("parent_span_id").cloned(),
            request_id: meta.get("request_id").cloned(),
        })
    }
}

/// Manages active traces and spans without relying on global mutable state.
#[derive(Debug, Default)]
pub struct TraceContextManager {
    active_spans: RwLock<HashMap<String, TraceContext>>,
}

impl TraceContextManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts and registers a new root trace.
    pub fn start_trace(&self, request_id: Option<String>) -> TraceContext {
        let ctx = TraceContext::new_root(request_id);
        self.active_spans
            .write()
            .expect("trace manager lock poisoned")
            .insert(ctx.span_id.clone(), ctx.clone());
        ctx
    }

    /// Starts and registers a child span under `parent`.
    pub fn start_child_span(&self, parent: &TraceContext) -> TraceContext {
        let child = parent.child_span();
        self.active_spans
            .write()
            .expect("trace manager lock poisoned")
            .insert(child.span_id.clone(), child.clone());
        child
    }

    /// Looks up an active span by `span_id`.
    pub fn get_span(&self, span_id: &str) -> Option<TraceContext> {
        self.active_spans
            .read()
            .expect("trace manager lock poisoned")
            .get(span_id)
            .cloned()
    }

    /// Completes and removes a span from active tracking.
    pub fn finish_span(&self, span_id: &str) -> Option<TraceContext> {
        self.active_spans
            .write()
            .expect("trace manager lock poisoned")
            .remove(span_id)
    }

    /// Returns the number of currently active spans.
    pub fn active_count(&self) -> usize {
        self.active_spans
            .read()
            .expect("trace manager lock poisoned")
            .len()
    }
}

// ============================================================================
// 2. Sensitive Data Redaction Engine (ADR-012 §11)
// ============================================================================

/// Configuration for `RedactionEngine`.
#[derive(Debug, Clone)]
pub struct RedactionConfig {
    pub sensitive_key_fragments: Vec<String>,
    pub sensitive_query_params: Vec<String>,
    pub max_depth: usize,
    pub max_message_bytes: usize,
    pub max_fields: usize,
}

impl Default for RedactionConfig {
    fn default() -> Self {
        Self {
            sensitive_key_fragments: vec![
                "password",
                "secret",
                "token",
                "api_key",
                "apikey",
                "authorization",
                "cookie",
                "set-cookie",
                "credential",
                "private_key",
                "privatekey",
                "session_id",
                "session",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            sensitive_query_params: vec![
                "token",
                "access_token",
                "refresh_token",
                "api_key",
                "apikey",
                "key",
                "secret",
                "password",
                "session",
                "session_id",
                "auth",
                "code",
                "signature",
                "sig",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            max_depth: DEFAULT_MAX_REDACTION_DEPTH,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_fields: DEFAULT_MAX_FIELDS,
        }
    }
}

/// Redacts credentials, tokens, headers, cookies, and sensitive URL query parameters.
#[derive(Debug, Clone)]
pub struct RedactionEngine {
    config: RedactionConfig,
}

impl Default for RedactionEngine {
    fn default() -> Self {
        Self::new(RedactionConfig::default())
    }
}

impl RedactionEngine {
    pub fn new(config: RedactionConfig) -> Self {
        Self { config }
    }

    pub fn is_sensitive_key(&self, key: &str) -> bool {
        let lower = key.to_ascii_lowercase();
        self.config
            .sensitive_key_fragments
            .iter()
            .any(|frag| lower.contains(frag.as_str()))
    }

    pub fn is_sensitive_query_param(&self, param: &str) -> bool {
        let lower = param.to_ascii_lowercase();
        self.config
            .sensitive_query_params
            .iter()
            .any(|p| p == &lower)
    }

    /// Recursively redacts sensitive keys and values in a JSON `Value`, enforcing depth/field bounds.
    pub fn redact_value(&self, value: Value) -> Value {
        self.redact_value_inner(value, 0)
    }

    fn redact_value_inner(&self, value: Value, depth: usize) -> Value {
        if depth >= self.config.max_depth {
            return Value::String("[MAX_DEPTH_EXCEEDED]".to_string());
        }
        match value {
            Value::Object(map) => {
                let mut redacted = Map::new();
                for (idx, (k, v)) in map.into_iter().enumerate() {
                    if idx >= self.config.max_fields {
                        redacted.insert(
                            "_truncated".to_string(),
                            Value::String("max_fields_exceeded".to_string()),
                        );
                        break;
                    }
                    if self.is_sensitive_key(&k) {
                        redacted.insert(k, Value::String(REDACTED.to_string()));
                    } else {
                        redacted.insert(k, self.redact_value_inner(v, depth + 1));
                    }
                }
                Value::Object(redacted)
            }
            Value::Array(items) => Value::Array(
                items
                    .into_iter()
                    .take(self.config.max_fields)
                    .map(|item| self.redact_value_inner(item, depth + 1))
                    .collect(),
            ),
            Value::String(s) => Value::String(self.sanitize_string_value(&s)),
            other => other,
        }
    }

    /// Redacts a single HTTP header value if its name is sensitive.
    pub fn redact_header(&self, name: &str, value: &str) -> String {
        let lower = name.to_ascii_lowercase();
        if lower == "authorization" {
            if let Some((scheme, _)) = value.trim().split_once(' ') {
                return format!("{scheme} {REDACTED}");
            }
            return REDACTED.to_string();
        }
        if lower == "cookie" || lower == "set-cookie" || self.is_sensitive_key(&lower) {
            return REDACTED.to_string();
        }
        self.sanitize_string_value(value)
    }

    /// Redacts a map of HTTP headers.
    pub fn redact_headers(&self, headers: &HashMap<String, String>) -> HashMap<String, String> {
        headers
            .iter()
            .map(|(k, v)| (k.clone(), self.redact_header(k, v)))
            .collect()
    }

    /// Sanitizes sensitive query parameters in a URL string.
    pub fn sanitize_url(&self, raw_url: &str) -> String {
        let Some((base, rest)) = raw_url.split_once('?') else {
            return raw_url.to_string();
        };
        let (query, fragment) = match rest.split_once('#') {
            Some((q, f)) => (q, Some(f)),
            None => (rest, None),
        };
        let sanitized_pairs: Vec<String> = query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((k, _v)) if self.is_sensitive_query_param(k) => format!("{k}={REDACTED}"),
                _ => pair.to_string(),
            })
            .collect();
        let mut out = format!("{base}?{}", sanitized_pairs.join("&"));
        if let Some(frag) = fragment {
            out.push('#');
            out.push_str(frag);
        }
        out
    }

    /// Sanitizes a log message: truncates to `max_message_bytes`, redacts Bearer tokens and URLs.
    pub fn sanitize_message(&self, msg: &str) -> String {
        let truncated = if msg.len() > self.config.max_message_bytes {
            let mut end = self.config.max_message_bytes;
            while !msg.is_char_boundary(end) && end > 0 {
                end -= 1;
            }
            &msg[..end]
        } else {
            msg
        };
        self.sanitize_string_value(truncated)
    }

    fn sanitize_string_value(&self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        for (i, token) in input.split(' ').enumerate() {
            if i > 0 {
                out.push(' ');
            }
            if token.starts_with("http://") || token.starts_with("https://") {
                out.push_str(&self.sanitize_url(token));
            } else {
                out.push_str(token);
            }
        }
        // Redact "Bearer <token>" patterns
        if let Some(idx) = out.find("Bearer ") {
            let prefix = &out[..idx + "Bearer ".len()];
            let rest = &out[idx + "Bearer ".len()..];
            let token_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let suffix = &rest[token_end..];
            return format!("{prefix}{REDACTED}{suffix}");
        }
        out
    }
}

// ============================================================================
// 3. Metrics Registry & Bounded Cardinality (ADR-012 §8, §16.3)
// ============================================================================

/// High-level metric categories defined by ADR-012 §8.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MetricCategory {
    Engine,
    Extension,
    Runtime,
    Http,
    Storage,
    Dependency,
}

/// Summary statistics for a histogram metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistogramSummary {
    pub count: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
}

/// Point-in-time snapshot of all collected metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsSnapshot {
    pub counters: BTreeMap<String, u64>,
    pub gauges: BTreeMap<String, f64>,
    pub histograms: BTreeMap<String, HistogramSummary>,
    pub rejected_label_updates: u64,
}

/// Metrics interface implemented by `MetricsRegistry` and external backends (ADR-012 §16.3).
pub trait MetricsProvider: Send + Sync {
    fn counter(&self, name: &str, value: u64);
    fn gauge(&self, name: &str, value: f64);
    fn histogram(&self, name: &str, value: f64);

    fn counter_with_labels(&self, name: &str, value: u64, _labels: &[(&str, &str)]) {
        self.counter(name, value);
    }

    fn gauge_with_labels(&self, name: &str, value: f64, _labels: &[(&str, &str)]) {
        self.gauge(name, value);
    }

    fn histogram_with_labels(&self, name: &str, value: f64, _labels: &[(&str, &str)]) {
        self.histogram(name, value);
    }
}

const DISALLOWED_LABEL_KEYS: &[&str] = &[
    "url",
    "full_url",
    "request_id",
    "trace_id",
    "span_id",
    "user_id",
    "error_message",
];

/// Thread-safe metrics registry enforcing bounded label cardinality (ADR-012 §8.3).
#[derive(Debug)]
pub struct MetricsRegistry {
    max_labels_per_metric: usize,
    max_label_value_len: usize,
    max_series_per_metric: usize,
    counters: RwLock<BTreeMap<String, u64>>,
    gauges: RwLock<BTreeMap<String, f64>>,
    histograms: RwLock<BTreeMap<String, HistogramSummary>>,
    series_per_metric: RwLock<HashMap<String, HashSet<String>>>,
    categories: RwLock<BTreeMap<String, MetricCategory>>,
    rejected_label_updates: AtomicU64,
}

impl Default for MetricsRegistry {
    fn default() -> Self {
        Self::new(4, 64, 128)
    }
}

impl MetricsRegistry {
    pub fn new(
        max_labels_per_metric: usize,
        max_label_value_len: usize,
        max_series_per_metric: usize,
    ) -> Self {
        Self {
            max_labels_per_metric: max_labels_per_metric.max(1),
            max_label_value_len: max_label_value_len.max(8),
            max_series_per_metric: max_series_per_metric.max(1),
            counters: RwLock::new(BTreeMap::new()),
            gauges: RwLock::new(BTreeMap::new()),
            histograms: RwLock::new(BTreeMap::new()),
            series_per_metric: RwLock::new(HashMap::new()),
            categories: RwLock::new(BTreeMap::new()),
            rejected_label_updates: AtomicU64::new(0),
        }
    }

    /// Associates a metric name with a `MetricCategory`.
    pub fn register_category(&self, name: impl Into<String>, category: MetricCategory) {
        self.categories
            .write()
            .expect("metrics categories lock poisoned")
            .insert(name.into(), category);
    }

    /// Returns the registered category for a metric name, if any.
    pub fn category_of(&self, name: &str) -> Option<MetricCategory> {
        self.categories
            .read()
            .expect("metrics categories lock poisoned")
            .get(name)
            .copied()
    }

    fn format_series_key(&self, name: &str, labels: &[(&str, &str)]) -> Option<String> {
        if labels.is_empty() {
            return Some(name.to_string());
        }
        if labels.len() > self.max_labels_per_metric {
            self.rejected_label_updates.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let mut pairs = Vec::with_capacity(labels.len());
        for &(k, v) in labels {
            let lower_k = k.to_ascii_lowercase();
            if DISALLOWED_LABEL_KEYS.contains(&lower_k.as_str())
                || v.len() > self.max_label_value_len
            {
                self.rejected_label_updates.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            pairs.push(format!("{lower_k}={v}"));
        }
        pairs.sort();
        let key = format!("{name}{{{}}}", pairs.join(","));

        let mut series = self
            .series_per_metric
            .write()
            .expect("metrics series lock poisoned");
        let set = series.entry(name.to_string()).or_default();
        if !set.contains(&key) && set.len() >= self.max_series_per_metric {
            self.rejected_label_updates.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        set.insert(key.clone());
        Some(key)
    }

    /// Captures a point-in-time snapshot of all recorded metrics.
    pub fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            counters: self
                .counters
                .read()
                .expect("metrics counters lock poisoned")
                .clone(),
            gauges: self
                .gauges
                .read()
                .expect("metrics gauges lock poisoned")
                .clone(),
            histograms: self
                .histograms
                .read()
                .expect("metrics histograms lock poisoned")
                .clone(),
            rejected_label_updates: self.rejected_label_updates.load(Ordering::Relaxed),
        }
    }
}

impl MetricsProvider for MetricsRegistry {
    fn counter(&self, name: &str, value: u64) {
        self.counter_with_labels(name, value, &[]);
    }

    fn gauge(&self, name: &str, value: f64) {
        self.gauge_with_labels(name, value, &[]);
    }

    fn histogram(&self, name: &str, value: f64) {
        self.histogram_with_labels(name, value, &[]);
    }

    fn counter_with_labels(&self, name: &str, value: u64, labels: &[(&str, &str)]) {
        if let Some(key) = self.format_series_key(name, labels) {
            let mut guard = self
                .counters
                .write()
                .expect("metrics counters lock poisoned");
            *guard.entry(key).or_insert(0) += value;
        }
    }

    fn gauge_with_labels(&self, name: &str, value: f64, labels: &[(&str, &str)]) {
        if let Some(key) = self.format_series_key(name, labels) {
            self.gauges
                .write()
                .expect("metrics gauges lock poisoned")
                .insert(key, value);
        }
    }

    fn histogram_with_labels(&self, name: &str, value: f64, labels: &[(&str, &str)]) {
        if let Some(key) = self.format_series_key(name, labels) {
            let mut guard = self
                .histograms
                .write()
                .expect("metrics histograms lock poisoned");
            guard
                .entry(key)
                .and_modify(|h| {
                    h.count += 1;
                    h.sum += value;
                    if value < h.min {
                        h.min = value;
                    }
                    if value > h.max {
                        h.max = value;
                    }
                })
                .or_insert(HistogramSummary {
                    count: 1,
                    sum: value,
                    min: value,
                    max: value,
                });
        }
    }
}

// ============================================================================
// 4. Security Audit Trail (ADR-012 §10, §16.4)
// ============================================================================

/// Errors raised by `AuditSink` / `AuditLogger`.
#[derive(Debug, Error)]
pub enum AuditError {
    #[error("Audit storage error: {0}")]
    Storage(String),
    #[error("Audit serialization error: {0}")]
    Serialization(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditActor {
    #[serde(rename = "type")]
    pub actor_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditSubject {
    #[serde(rename = "type")]
    pub subject_type: String,
    pub id: String,
}

/// Immutable security audit record linked by SHA-256 hash chaining.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub event_id: String,
    pub timestamp_ms: u64,
    pub event_type: String,
    pub actor: AuditActor,
    pub subject: AuditSubject,
    pub action: String,
    pub resource: String,
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    pub prev_hash: String,
    pub hash: String,
}

/// Append-only durability interface for security audit events (ADR-012 §16.4).
#[async_trait]
pub trait AuditSink: Send + Sync {
    async fn append(&self, event: AuditEvent) -> Result<(), AuditError>;
}

/// In-memory append-only `AuditSink` suitable for embedded mode and testing.
#[derive(Debug, Default)]
pub struct InMemoryAuditSink {
    events: RwLock<Vec<AuditEvent>>,
}

impl InMemoryAuditSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<AuditEvent> {
        self.events
            .read()
            .expect("audit sink lock poisoned")
            .clone()
    }
}

#[async_trait]
impl AuditSink for InMemoryAuditSink {
    async fn append(&self, event: AuditEvent) -> Result<(), AuditError> {
        self.events
            .write()
            .expect("audit sink lock poisoned")
            .push(event);
        Ok(())
    }
}

/// Hash-chained security audit logger (`Hn = SHA256(RecordN + Hn-1)`).
pub struct AuditLogger {
    sink: Arc<dyn AuditSink>,
    last_hash: RwLock<String>,
    redaction: RedactionEngine,
}

impl AuditLogger {
    /// Genesis hash (`64` zeros) used as `H_-1`.
    pub fn genesis_hash() -> String {
        "0".repeat(64)
    }

    pub fn new(sink: Arc<dyn AuditSink>) -> Self {
        Self {
            sink,
            last_hash: RwLock::new(Self::genesis_hash()),
            redaction: RedactionEngine::default(),
        }
    }

    /// Computes the deterministic SHA-256 hash of an audit event chained with `prev_hash`.
    pub fn compute_hash(event: &AuditEvent, prev_hash: &str) -> Result<String, AuditError> {
        let payload = serde_json::json!({
            "eventId": event.event_id,
            "timestampMs": event.timestamp_ms,
            "eventType": event.event_type,
            "actor": event.actor,
            "subject": event.subject,
            "action": event.action,
            "resource": event.resource,
            "result": event.result,
            "details": event.details,
            "prevHash": prev_hash,
        });
        let bytes =
            serde_json::to_vec(&payload).map_err(|e| AuditError::Serialization(e.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        hasher.update(prev_hash.as_bytes());
        Ok(hex::encode(hasher.finalize()))
    }

    /// Records a security audit event, chaining its hash onto the previous record.
    #[allow(clippy::too_many_arguments)]
    pub async fn record(
        &self,
        event_type: impl Into<String>,
        actor: AuditActor,
        subject: AuditSubject,
        action: impl Into<String>,
        resource: impl Into<String>,
        result: impl Into<String>,
        details: Option<Value>,
    ) -> Result<AuditEvent, AuditError> {
        let redacted_details = details.map(|d| self.redaction.redact_value(d));
        let mut event = AuditEvent {
            event_id: format!("audit-{}", next_hex_id_16()),
            timestamp_ms: now_ms(),
            event_type: event_type.into(),
            actor,
            subject,
            action: action.into(),
            resource: resource.into(),
            result: result.into(),
            details: redacted_details,
            prev_hash: String::new(),
            hash: String::new(),
        };

        {
            let mut guard = self.last_hash.write().expect("audit hash lock poisoned");
            event.prev_hash = guard.clone();
            event.hash = Self::compute_hash(&event, &event.prev_hash)?;
            *guard = event.hash.clone();
        }

        self.sink.append(event.clone()).await?;
        Ok(event)
    }

    /// Verifies that a sequence of `AuditEvent`s forms an unbroken hash chain from genesis.
    pub fn verify_chain(events: &[AuditEvent]) -> bool {
        let mut expected_prev = Self::genesis_hash();
        for ev in events {
            if ev.prev_hash != expected_prev {
                return false;
            }
            let Ok(expected_hash) = Self::compute_hash(ev, &expected_prev) else {
                return false;
            };
            if ev.hash != expected_hash {
                return false;
            }
            expected_prev = ev.hash.clone();
        }
        true
    }
}

// ============================================================================
// 5. Diagnostic Buffer & Exporter Manager (ADR-012 §5, §12.4, §13)
// ============================================================================

/// Structured diagnostic event matching ADR-012 §5.1-5.2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEvent {
    pub timestamp_ms: u64,
    pub level: LogLevel,
    pub target: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Value>,
}

/// Bounded, non-blocking in-memory buffer for diagnostic events (ADR-012 §12.4).
#[derive(Debug)]
pub struct DiagnosticBuffer {
    capacity: usize,
    events: RwLock<VecDeque<DiagnosticEvent>>,
    dropped_count: AtomicU64,
    redaction: RedactionEngine,
}

impl Default for DiagnosticBuffer {
    fn default() -> Self {
        Self::new(1024)
    }
}

impl DiagnosticBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            events: RwLock::new(VecDeque::with_capacity(capacity.max(1))),
            dropped_count: AtomicU64::new(0),
            redaction: RedactionEngine::default(),
        }
    }

    /// Pushes an event after redaction; drops oldest event when full without blocking.
    pub fn push(&self, mut event: DiagnosticEvent) {
        event.message = self.redaction.sanitize_message(&event.message);
        event.fields = event.fields.map(|f| self.redaction.redact_value(f));

        let mut guard = self.events.write().expect("diagnostic buffer lock poisoned");
        if guard.len() >= self.capacity {
            guard.pop_front();
            self.dropped_count.fetch_add(1, Ordering::Relaxed);
        }
        guard.push_back(event);
    }

    /// Drains up to `max` events in FIFO order.
    pub fn drain(&self, max: usize) -> Vec<DiagnosticEvent> {
        let mut guard = self.events.write().expect("diagnostic buffer lock poisoned");
        let count = max.min(guard.len());
        guard.drain(..count).collect()
    }

    /// Returns a snapshot of buffered events without draining.
    pub fn snapshot(&self) -> Vec<DiagnosticEvent> {
        self.events
            .read()
            .expect("diagnostic buffer lock poisoned")
            .iter()
            .cloned()
            .collect()
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped_count.load(Ordering::Relaxed)
    }
}

/// Export target interface for operational diagnostic events (ADR-012 §13).
pub trait DiagnosticExporter: Send + Sync {
    fn name(&self) -> &str;
    fn export(&self, events: &[DiagnosticEvent]) -> Result<(), String>;
}

/// Exports diagnostic events as JSON lines into an in-memory buffer.
#[derive(Debug, Default)]
pub struct JsonLineExporter {
    lines: RwLock<Vec<String>>,
}

impl JsonLineExporter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines
            .read()
            .expect("json exporter lock poisoned")
            .clone()
    }
}

impl DiagnosticExporter for JsonLineExporter {
    fn name(&self) -> &str {
        "json_line"
    }

    fn export(&self, events: &[DiagnosticEvent]) -> Result<(), String> {
        let mut guard = self.lines.write().expect("json exporter lock poisoned");
        for ev in events {
            let line = serde_json::to_string(ev).map_err(|e| e.to_string())?;
            guard.push(line);
        }
        Ok(())
    }
}

type CallbackFn = dyn Fn(&[DiagnosticEvent]) -> Result<(), String> + Send + Sync;

/// Exports diagnostic events via a host-provided callback (Embedded Mode).
pub struct CallbackExporter {
    name: String,
    callback: Arc<CallbackFn>,
}

impl CallbackExporter {
    pub fn new(
        name: impl Into<String>,
        callback: Arc<CallbackFn>,
    ) -> Self {
        Self {
            name: name.into(),
            callback,
        }
    }
}

impl DiagnosticExporter for CallbackExporter {
    fn name(&self) -> &str {
        &self.name
    }

    fn export(&self, events: &[DiagnosticEvent]) -> Result<(), String> {
        (self.callback)(events)
    }
}

/// Result of flushing `DiagnosticBuffer` across registered exporters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub exported_events: usize,
    pub succeeded_exporters: Vec<String>,
    pub failed_exporters: Vec<(String, String)>,
}

/// Coordinates multiple `DiagnosticExporter`s while isolating exporter failures/panics.
#[derive(Default)]
pub struct ExporterManager {
    exporters: RwLock<Vec<Arc<dyn DiagnosticExporter>>>,
}

impl ExporterManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, exporter: Arc<dyn DiagnosticExporter>) {
        self.exporters
            .write()
            .expect("exporter manager lock poisoned")
            .push(exporter);
    }

    /// Drains up to `batch_size` events from `buffer` and dispatches to all exporters.
    /// Failures or panics in one exporter never stop other exporters or crash the engine.
    pub fn flush(&self, buffer: &DiagnosticBuffer, batch_size: usize) -> ExportReport {
        let events = buffer.drain(batch_size);
        let exported_events = events.len();
        let exporters = self
            .exporters
            .read()
            .expect("exporter manager lock poisoned")
            .clone();

        let mut succeeded_exporters = Vec::new();
        let mut failed_exporters = Vec::new();

        if events.is_empty() {
            return ExportReport {
                exported_events: 0,
                succeeded_exporters,
                failed_exporters,
            };
        }

        for exporter in exporters {
            let name = exporter.name().to_string();
            let result = catch_unwind(AssertUnwindSafe(|| exporter.export(&events)));
            match result {
                Ok(Ok(())) => succeeded_exporters.push(name),
                Ok(Err(err)) => failed_exporters.push((name, err)),
                Err(_) => failed_exporters.push((name, "exporter panicked".to_string())),
            }
        }

        ExportReport {
            exported_events,
            succeeded_exporters,
            failed_exporters,
        }
    }
}

// ============================================================================
// 6. Health Model (ADR-012 §14.2-14.3)
// ============================================================================

/// Engine and component operational health states (ADR-012 §14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HealthState {
    Healthy,
    Degraded,
    Unhealthy,
    Starting,
    Stopping,
}

/// Health status of an individual engine subsystem/component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentHealthStatus {
    pub state: HealthState,
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Aggregate health report for the engine and all registered components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub engine: HealthState,
    pub components: BTreeMap<String, ComponentHealthStatus>,
}

/// Tracks engine and subsystem health states.
#[derive(Debug)]
pub struct HealthMonitor {
    engine_state: RwLock<HealthState>,
    components: RwLock<BTreeMap<String, ComponentHealthStatus>>,
}

impl Default for HealthMonitor {
    fn default() -> Self {
        Self::new(HealthState::Starting)
    }
}

impl HealthMonitor {
    pub fn new(initial: HealthState) -> Self {
        Self {
            engine_state: RwLock::new(initial),
            components: RwLock::new(BTreeMap::new()),
        }
    }

    pub fn set_engine_state(&self, state: HealthState) {
        *self
            .engine_state
            .write()
            .expect("health engine lock poisoned") = state;
    }

    pub fn set_component_health(
        &self,
        component: impl Into<String>,
        state: HealthState,
        configured: bool,
        message: Option<String>,
    ) {
        self.components
            .write()
            .expect("health components lock poisoned")
            .insert(
                component.into(),
                ComponentHealthStatus {
                    state,
                    configured,
                    message,
                },
            );
    }

    pub fn report(&self) -> HealthReport {
        HealthReport {
            engine: *self.engine_state.read().expect("health engine lock poisoned"),
            components: self
                .components
                .read()
                .expect("health components lock poisoned")
                .clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn trace_context_propagation_and_w3c() {
        let mgr = TraceContextManager::new();
        let root = mgr.start_trace(Some("req-100".into()));
        assert_eq!(root.trace_id.len(), 32);
        assert_eq!(root.span_id.len(), 16);
        assert!(root.parent_span_id.is_none());

        let child = mgr.start_child_span(&root);
        assert_eq!(child.trace_id, root.trace_id);
        assert_eq!(child.parent_span_id.as_deref(), Some(root.span_id.as_str()));
        assert_eq!(mgr.active_count(), 2);

        let tp = child.to_w3c_traceparent().unwrap();
        let parsed = TraceContext::from_w3c_traceparent(&tp, Some("req-100".into())).unwrap();
        assert_eq!(parsed.trace_id, child.trace_id);
        assert_eq!(parsed.parent_span_id.as_deref(), Some(child.span_id.as_str()));

        let ipc = child.to_ipc_metadata();
        let restored = TraceContext::from_ipc_metadata(&ipc).unwrap();
        assert_eq!(restored, child);

        mgr.finish_span(&child.span_id);
        mgr.finish_span(&root.span_id);
        assert_eq!(mgr.active_count(), 0);
    }

    #[test]
    fn redaction_engine_sanitizes_headers_urls_and_json() {
        let engine = RedactionEngine::default();
        assert_eq!(
            engine.redact_header("Authorization", "Bearer super-secret-jwt"),
            "Bearer [REDACTED]"
        );
        assert_eq!(engine.redact_header("Cookie", "sid=abc123"), "[REDACTED]");
        assert_eq!(
            engine.redact_header("Set-Cookie", "sid=abc123; HttpOnly"),
            "[REDACTED]"
        );

        let sanitized = engine.sanitize_url("https://api.example.com/v1/items?page=2&api_key=xyz&token=abc#frag");
        assert_eq!(
            sanitized,
            "https://api.example.com/v1/items?page=2&api_key=[REDACTED]&token=[REDACTED]#frag"
        );

        let val = engine.redact_value(json!({
            "user": "alice",
            "password": "pw",
            "nested": { "access_token": "tok", "ok": "https://x.test/?secret=123&q=hi" }
        }));
        assert_eq!(val["user"], "alice");
        assert_eq!(val["password"], "[REDACTED]");
        assert_eq!(val["nested"]["access_token"], "[REDACTED]");
        assert_eq!(
            val["nested"]["ok"],
            "https://x.test/?secret=[REDACTED]&q=hi"
        );
    }

    #[test]
    fn metrics_registry_enforces_bounded_cardinality() {
        let reg = MetricsRegistry::new(2, 16, 2);
        reg.register_category("uee_http_requests_total", MetricCategory::Http);
        assert_eq!(
            reg.category_of("uee_http_requests_total"),
            Some(MetricCategory::Http)
        );

        reg.counter_with_labels("uee_http_requests_total", 1, &[("status", "200")]);
        reg.counter_with_labels("uee_http_requests_total", 2, &[("status", "404")]);
        // Exceeds max_series_per_metric = 2
        reg.counter_with_labels("uee_http_requests_total", 1, &[("status", "500")]);
        // Disallowed high-cardinality label
        reg.counter_with_labels("uee_http_requests_total", 1, &[("request_id", "req-1")]);

        reg.gauge("uee_engine_uptime_seconds", 42.5);
        reg.histogram("uee_http_request_duration_seconds", 0.1);
        reg.histogram("uee_http_request_duration_seconds", 0.3);

        let snap = reg.snapshot();
        assert_eq!(snap.rejected_label_updates, 2);
        assert_eq!(snap.counters.get("uee_http_requests_total{status=200}"), Some(&1));
        assert_eq!(snap.gauges.get("uee_engine_uptime_seconds"), Some(&42.5));
        let hist = snap.histograms.get("uee_http_request_duration_seconds").unwrap();
        assert_eq!(hist.count, 2);
        assert!((hist.sum - 0.4).abs() < 1e-9);
    }

    fn block_on_ready<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        const VTABLE: RawWakerVTable = RawWakerVTable::new(
            |p| RawWaker::new(p, &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut pinned = Box::pin(fut);
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("future unexpectedly returned Pending"),
        }
    }

    #[test]
    fn audit_logger_hash_chain_and_tamper_detection() {
        let sink = Arc::new(InMemoryAuditSink::new());
        let logger = AuditLogger::new(sink.clone());

        block_on_ready(logger.record(
            "security.permission.granted",
            AuditActor {
                actor_type: "user".into(),
                id: Some("admin".into()),
            },
            AuditSubject {
                subject_type: "extension".into(),
                id: "com.example.ext".into(),
            },
            "grant_permission",
            "network.http",
            "success",
            Some(json!({"token": "should-be-redacted"})),
        ))
        .unwrap();

        block_on_ready(logger.record(
            "security.extension.installed",
            AuditActor {
                actor_type: "system".into(),
                id: None,
            },
            AuditSubject {
                subject_type: "extension".into(),
                id: "com.example.ext".into(),
            },
            "install",
            "package",
            "success",
            None,
        ))
        .unwrap();

        let mut events = sink.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].details.as_ref().unwrap()["token"], "[REDACTED]");
        assert!(AuditLogger::verify_chain(&events));

        // Tamper with record 0
        events[0].result = "denied".into();
        assert!(!AuditLogger::verify_chain(&events));
    }

    #[test]
    fn diagnostic_buffer_and_isolated_exporters() {
        let buffer = DiagnosticBuffer::new(2);
        for i in 0..3 {
            buffer.push(DiagnosticEvent {
                timestamp_ms: i,
                level: LogLevel::Info,
                target: "uee.core".into(),
                message: format!("msg {i} Bearer secret123"),
                engine_instance_id: None,
                extension_id: Some("ext.a".into()),
                source_instance_id: None,
                request_id: None,
                trace_id: None,
                span_id: None,
                error_code: None,
                runtime: None,
                platform: None,
                fields: None,
            });
        }
        assert_eq!(buffer.dropped_count(), 1);

        let json_exporter = Arc::new(JsonLineExporter::new());
        let failing_exporter = Arc::new(CallbackExporter::new(
            "failing",
            Arc::new(|_| Err("backend down".into())),
        ));
        let panicking_exporter = Arc::new(CallbackExporter::new(
            "panicking",
            Arc::new(|_| panic!("boom")),
        ));

        let mgr = ExporterManager::new();
        mgr.register(failing_exporter);
        mgr.register(panicking_exporter);
        mgr.register(json_exporter.clone());

        let report = mgr.flush(&buffer, 10);
        assert_eq!(report.exported_events, 2);
        assert_eq!(report.succeeded_exporters, vec!["json_line".to_string()]);
        assert_eq!(report.failed_exporters.len(), 2);
        assert_eq!(json_exporter.lines().len(), 2);
        assert!(json_exporter.lines()[0].contains("Bearer [REDACTED]"));
    }

    #[test]
    fn health_monitor_tracks_engine_and_components() {
        let monitor = HealthMonitor::new(HealthState::Starting);
        monitor.set_engine_state(HealthState::Healthy);
        monitor.set_component_health("storage", HealthState::Healthy, true, None);
        monitor.set_component_health(
            "jvm_runtime",
            HealthState::Unhealthy,
            false,
            Some("not configured".into()),
        );
        let report = monitor.report();
        assert_eq!(report.engine, HealthState::Healthy);
        assert_eq!(report.components["storage"].state, HealthState::Healthy);
        assert!(!report.components["jvm_runtime"].configured);
    }
}
