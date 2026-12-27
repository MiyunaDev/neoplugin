//! Runtime supervision, health states, and exponential-backoff recovery (ADR-016 §11-12).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::Duration;

/// Runtime health states monitored by `RuntimeSupervisor` (ADR-016 §11.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuntimeHealthState {
    Healthy,
    Degraded,
    Unresponsive,
    Crashed,
    Restarting,
    Stopped,
}

/// Restart policy for supervised runtimes/extensions (ADR-016 §12.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartPolicy {
    Never,
    OnFailure,
    Always,
    Manual,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self::OnFailure
    }
}

/// Exponential backoff configuration with bounded jitter (ADR-016 §12.3).
#[derive(Debug, Clone, PartialEq)]
pub struct BackoffConfig {
    pub initial_delay: Duration,
    pub multiplier: f64,
    pub max_delay: Duration,
    pub max_attempts: u32,
}

impl Default for BackoffConfig {
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_secs(1),
            multiplier: 2.0,
            max_delay: Duration::from_secs(60),
            max_attempts: 5,
        }
    }
}

impl BackoffConfig {
    /// Computes the delay for `attempt` (0-indexed) with +/-20% jitter.
    pub fn delay_for_attempt(&self, attempt: u32, jitter_seed: u64) -> Duration {
        let base_secs = self.initial_delay.as_secs_f64() * self.multiplier.powi(attempt as i32);
        let capped = base_secs.min(self.max_delay.as_secs_f64());
        // Deterministic +/- 20% jitter derived from seed
        let norm = ((jitter_seed % 41) as f64 - 20.0) / 100.0; // [-0.20, +0.20]
        let jittered = (capped * (1.0 + norm)).max(0.001);
        Duration::from_secs_f64(jittered)
    }
}

/// Outcome of evaluating a runtime crash or stop against its `RestartPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryDecision {
    RestartAfter(Duration),
    MarkFailed,
    LeaveStopped,
}

#[derive(Debug, Clone)]
struct SupervisedEntry {
    health: RuntimeHealthState,
    policy: RestartPolicy,
    backoff: BackoffConfig,
    restart_attempts: u32,
    crash_count: u64,
}

impl Default for SupervisedEntry {
    fn default() -> Self {
        Self {
            health: RuntimeHealthState::Healthy,
            policy: RestartPolicy::default(),
            backoff: BackoffConfig::default(),
            restart_attempts: 0,
            crash_count: 0,
        }
    }
}

/// Monitors runtime health and enforces restart policies with exponential backoff.
#[derive(Debug, Default)]
pub struct RuntimeSupervisor {
    entries: RwLock<HashMap<String, SupervisedEntry>>,
    jitter_seq: AtomicU64,
}

impl RuntimeSupervisor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &self,
        id: impl Into<String>,
        policy: RestartPolicy,
        backoff: BackoffConfig,
    ) {
        self.entries
            .write()
            .expect("supervisor entries lock poisoned")
            .insert(
                id.into(),
                SupervisedEntry {
                    health: RuntimeHealthState::Healthy,
                    policy,
                    backoff,
                    restart_attempts: 0,
                    crash_count: 0,
                },
            );
    }

    pub fn health(&self, id: &str) -> RuntimeHealthState {
        self.entries
            .read()
            .expect("supervisor entries lock poisoned")
            .get(id)
            .map(|e| e.health)
            .unwrap_or(RuntimeHealthState::Stopped)
    }

    pub fn set_health(&self, id: &str, health: RuntimeHealthState) {
        let mut guard = self
            .entries
            .write()
            .expect("supervisor entries lock poisoned");
        let entry = guard.entry(id.to_string()).or_default();
        entry.health = health;
        if health == RuntimeHealthState::Healthy {
            entry.restart_attempts = 0;
        }
    }

    pub fn crash_count(&self, id: &str) -> u64 {
        self.entries
            .read()
            .expect("supervisor entries lock poisoned")
            .get(id)
            .map(|e| e.crash_count)
            .unwrap_or(0)
    }

    /// Records a runtime crash and returns the `RecoveryDecision` per policy and backoff limit.
    pub fn record_crash(&self, id: &str) -> RecoveryDecision {
        let mut guard = self
            .entries
            .write()
            .expect("supervisor entries lock poisoned");
        let entry = guard.entry(id.to_string()).or_default();
        entry.health = RuntimeHealthState::Crashed;
        entry.crash_count += 1;

        match entry.policy {
            RestartPolicy::Never | RestartPolicy::Manual => RecoveryDecision::MarkFailed,
            RestartPolicy::OnFailure | RestartPolicy::Always => {
                if entry.restart_attempts >= entry.backoff.max_attempts {
                    RecoveryDecision::MarkFailed
                } else {
                    let seed = self.jitter_seq.fetch_add(1, Ordering::Relaxed);
                    let delay = entry.backoff.delay_for_attempt(entry.restart_attempts, seed);
                    entry.restart_attempts += 1;
                    entry.health = RuntimeHealthState::Restarting;
                    RecoveryDecision::RestartAfter(delay)
                }
            }
        }
    }

    /// Records a clean stop and evaluates `RestartPolicy::Always`.
    pub fn record_stopped(&self, id: &str) -> RecoveryDecision {
        let mut guard = self
            .entries
            .write()
            .expect("supervisor entries lock poisoned");
        let entry = guard.entry(id.to_string()).or_default();
        entry.health = RuntimeHealthState::Stopped;
        match entry.policy {
            RestartPolicy::Always => {
                if entry.restart_attempts >= entry.backoff.max_attempts {
                    RecoveryDecision::MarkFailed
                } else {
                    let seed = self.jitter_seq.fetch_add(1, Ordering::Relaxed);
                    let delay = entry.backoff.delay_for_attempt(entry.restart_attempts, seed);
                    entry.restart_attempts += 1;
                    entry.health = RuntimeHealthState::Restarting;
                    RecoveryDecision::RestartAfter(delay)
                }
            }
            _ => RecoveryDecision::LeaveStopped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supervisor_exponential_backoff_and_max_attempts() {
        let sup = RuntimeSupervisor::new();
        sup.register(
            "ext.crashy",
            RestartPolicy::OnFailure,
            BackoffConfig {
                initial_delay: Duration::from_secs(1),
                multiplier: 2.0,
                max_delay: Duration::from_secs(10),
                max_attempts: 3,
            },
        );

        assert!(matches!(
            sup.record_crash("ext.crashy"),
            RecoveryDecision::RestartAfter(_)
        ));
        assert_eq!(sup.health("ext.crashy"), RuntimeHealthState::Restarting);
        assert!(matches!(
            sup.record_crash("ext.crashy"),
            RecoveryDecision::RestartAfter(_)
        ));
        assert!(matches!(
            sup.record_crash("ext.crashy"),
            RecoveryDecision::RestartAfter(_)
        ));
        // 4th crash exceeds max_attempts = 3
        assert_eq!(sup.record_crash("ext.crashy"), RecoveryDecision::MarkFailed);
        assert_eq!(sup.crash_count("ext.crashy"), 4);

        // Healthy resets attempt counter
        sup.set_health("ext.crashy", RuntimeHealthState::Healthy);
        assert!(matches!(
            sup.record_crash("ext.crashy"),
            RecoveryDecision::RestartAfter(_)
        ));
    }
}
