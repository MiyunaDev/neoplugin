//! Retry policy with idempotency rules, `Retry-After` support, and exponential backoff + jitter (ADR-017 Section 5.4).

use crate::error::NetworkError;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Retry policy for transient network and HTTP failures (ADR-017 Section 5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryPolicy {
    pub max_retries: usize,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    pub jitter_factor: f64,
    pub retry_on_status: Vec<u16>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay_ms: 200,
            max_delay_ms: 10_000,
            jitter_factor: 0.25,
            retry_on_status: vec![429, 502, 503, 504],
        }
    }
}

impl RetryPolicy {
    /// Returns `true` if the HTTP method is safe to retry.
    /// `GET`, `HEAD`, `OPTIONS` are idempotent by default.
    /// `PUT`, `DELETE`, `POST` require an explicit `Idempotency-Key` header.
    pub fn is_method_retryable(method: &str, has_idempotency_key: bool) -> bool {
        match method.to_ascii_uppercase().as_str() {
            "GET" | "HEAD" | "OPTIONS" => true,
            "PUT" | "DELETE" | "POST" => has_idempotency_key,
            _ => false,
        }
    }

    /// Returns `true` if the HTTP status code warrants a retry (never retries 401/403).
    pub fn should_retry_status(&self, status: u16, attempt: usize) -> bool {
        if attempt >= self.max_retries || status == 401 || status == 403 {
            return false;
        }
        self.retry_on_status.contains(&status)
    }

    /// Returns `true` if a `NetworkError` is retryable for the given attempt.
    pub fn should_retry_error(&self, err: &NetworkError, attempt: usize) -> bool {
        attempt < self.max_retries && err.retryable
    }

    /// Parses an HTTP `Retry-After` header value (integer seconds).
    pub fn parse_retry_after(value: &str) -> Option<Duration> {
        let trimmed = value.trim();
        if let Ok(secs) = trimmed.parse::<u64>() {
            return Some(Duration::from_secs(secs));
        }
        None
    }

    /// Computes exponential backoff delay with bounded jitter, respecting `Retry-After` if larger.
    /// `jitter_unit` should be in `[0.0, 1.0]` (e.g. derived from request hash or PRNG).
    pub fn compute_delay(
        &self,
        attempt: usize,
        retry_after: Option<Duration>,
        jitter_unit: f64,
    ) -> Duration {
        let exp_factor = 1u64.checked_shl(attempt.min(16) as u32).unwrap_or(u64::MAX);
        let raw_ms = self.base_delay_ms.saturating_mul(exp_factor).min(self.max_delay_ms);

        let clamped_unit = jitter_unit.clamp(0.0, 1.0);
        let jitter_range = (raw_ms as f64) * self.jitter_factor.clamp(0.0, 1.0);
        let jitter_ms = (jitter_range * clamped_unit) as u64;
        let backoff = Duration::from_millis(raw_ms.saturating_add(jitter_ms).min(self.max_delay_ms));

        match retry_after {
            Some(ra) if ra > backoff => ra,
            _ => backoff,
        }
    }
}
