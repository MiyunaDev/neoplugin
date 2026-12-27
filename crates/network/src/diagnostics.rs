//! Network connectivity state and observability diagnostics (ADR-017 Section 17 & 19).

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Operational connectivity state indicator (ADR-017 Section 17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConnectivityState {
    Online,
    Offline,
    Degraded,
    #[default]
    Unknown,
}

/// Point-in-time snapshot of network metrics (ADR-017 Section 19).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMetricsSnapshot {
    pub connectivity: ConnectivityState,
    pub total_requests: u64,
    pub successful_requests: u64,
    pub failed_requests: u64,
    pub connection_failures: u64,
    pub tls_failures: u64,
    pub dns_lookups: u64,
    pub redirect_count: u64,
    pub retry_count: u64,
    pub rate_limit_events: u64,
    pub active_connections: u64,
    pub active_downloads: u64,
    pub bytes_transferred: u64,
    pub total_latency_ms: u64,
}

/// Thread-safe network metrics and connectivity tracker.
#[derive(Debug, Clone, Default)]
pub struct NetworkDiagnostics {
    inner: Arc<DiagnosticsInner>,
}

#[derive(Debug, Default)]
struct DiagnosticsInner {
    connectivity: RwLock<ConnectivityState>,
    total_requests: AtomicU64,
    successful_requests: AtomicU64,
    failed_requests: AtomicU64,
    connection_failures: AtomicU64,
    tls_failures: AtomicU64,
    dns_lookups: AtomicU64,
    redirect_count: AtomicU64,
    retry_count: AtomicU64,
    rate_limit_events: AtomicU64,
    active_connections: AtomicU64,
    active_downloads: AtomicU64,
    bytes_transferred: AtomicU64,
    total_latency_ms: AtomicU64,
}

impl NetworkDiagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_connectivity(&self, state: ConnectivityState) {
        let mut guard = self
            .inner
            .connectivity
            .write()
            .expect("connectivity lock poisoned");
        *guard = state;
    }

    pub fn connectivity(&self) -> ConnectivityState {
        *self
            .inner
            .connectivity
            .read()
            .expect("connectivity lock poisoned")
    }

    pub fn record_request_start(&self) {
        self.inner.total_requests.fetch_add(1, Ordering::Relaxed);
        self.inner.active_connections.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_request_success(&self, bytes: u64, latency_ms: u64) {
        self.inner
            .active_connections
            .fetch_sub(1, Ordering::Relaxed);
        self.inner
            .successful_requests
            .fetch_add(1, Ordering::Relaxed);
        self.inner
            .bytes_transferred
            .fetch_add(bytes, Ordering::Relaxed);
        self.inner
            .total_latency_ms
            .fetch_add(latency_ms, Ordering::Relaxed);
    }

    pub fn record_request_failure(&self, latency_ms: u64) {
        self.inner
            .active_connections
            .fetch_sub(1, Ordering::Relaxed);
        self.inner.failed_requests.fetch_add(1, Ordering::Relaxed);
        self.inner
            .total_latency_ms
            .fetch_add(latency_ms, Ordering::Relaxed);
    }

    pub fn record_connection_failure(&self) {
        self.inner
            .connection_failures
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_tls_failure(&self) {
        self.inner.tls_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_dns_lookup(&self) {
        self.inner.dns_lookups.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_redirect(&self) {
        self.inner.redirect_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_retry(&self) {
        self.inner.retry_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_rate_limit(&self) {
        self.inner.rate_limit_events.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_active_downloads(&self) {
        self.inner.active_downloads.fetch_add(1, Ordering::Relaxed);
    }

    pub fn dec_active_downloads(&self) {
        self.inner.active_downloads.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn add_bytes_transferred(&self, bytes: u64) {
        self.inner
            .bytes_transferred
            .fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> NetworkMetricsSnapshot {
        NetworkMetricsSnapshot {
            connectivity: self.connectivity(),
            total_requests: self.inner.total_requests.load(Ordering::Relaxed),
            successful_requests: self.inner.successful_requests.load(Ordering::Relaxed),
            failed_requests: self.inner.failed_requests.load(Ordering::Relaxed),
            connection_failures: self.inner.connection_failures.load(Ordering::Relaxed),
            tls_failures: self.inner.tls_failures.load(Ordering::Relaxed),
            dns_lookups: self.inner.dns_lookups.load(Ordering::Relaxed),
            redirect_count: self.inner.redirect_count.load(Ordering::Relaxed),
            retry_count: self.inner.retry_count.load(Ordering::Relaxed),
            rate_limit_events: self.inner.rate_limit_events.load(Ordering::Relaxed),
            active_connections: self.inner.active_connections.load(Ordering::Relaxed),
            active_downloads: self.inner.active_downloads.load(Ordering::Relaxed),
            bytes_transferred: self.inner.bytes_transferred.load(Ordering::Relaxed),
            total_latency_ms: self.inner.total_latency_ms.load(Ordering::Relaxed),
        }
    }
}
