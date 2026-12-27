//! Persistent Event Journal trait and SQLite-ready in-memory implementation (ADR-018 Section 10).

use crate::events::{current_epoch_secs, UeeEvent};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use uee_core::UeeError;

/// SQLite DDL matching ADR-018 Section 10 for persistent storage adapters.
pub const JOURNAL_SQLITE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS event_journal (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT UNIQUE NOT NULL,
    event_type TEXT NOT NULL,
    event_version INTEGER NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_event_journal_type ON event_journal(event_type);
CREATE INDEX IF NOT EXISTS idx_event_journal_expires ON event_journal(expires_at);

CREATE TABLE IF NOT EXISTS event_acknowledgements (
    subscriber_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    acknowledged_at TEXT NOT NULL,
    PRIMARY KEY (subscriber_id, event_id)
);
"#;

/// A persisted event record with its assigned monotonic journal sequence number.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub sequence: u64,
    pub event: UeeEvent<Value>,
    pub created_at_epoch_secs: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch_secs: Option<u64>,
}

/// Persistent event journal supporting sequence numbers, idempotency, acknowledgements, and replay.
#[async_trait]
pub trait PersistentEventJournal: Send + Sync {
    /// Persists an event, returning its monotonic sequence number.
    ///
    /// Idempotent by `event_id`: if an event with the same `event_id` was already
    /// appended, returns the existing sequence number without duplicating the entry.
    async fn append(&self, event: UeeEvent<Value>, ttl_seconds: Option<u64>) -> Result<u64, UeeError>;

    /// Marks `event_id` as acknowledged by `subscriber_id`.
    async fn acknowledge(&self, subscriber_id: &str, event_id: &str) -> Result<(), UeeError>;

    /// Returns `true` if `subscriber_id` has acknowledged `event_id`.
    async fn is_acknowledged(&self, subscriber_id: &str, event_id: &str) -> Result<bool, UeeError>;

    /// Replays unacknowledged, non-expired events for `subscriber_id` starting at `from_sequence`.
    async fn replay(
        &self,
        subscriber_id: &str,
        from_sequence: Option<u64>,
        limit: usize,
    ) -> Result<Vec<JournalEntry>, UeeError>;

    /// Removes expired journal entries and returns the number purged.
    async fn purge_expired(&self) -> Result<usize, UeeError>;

    /// Returns the latest assigned sequence number (or 0 if empty).
    async fn latest_sequence(&self) -> Result<u64, UeeError>;
}

/// Thread-safe in-memory `PersistentEventJournal` with quota and retention support.
pub struct InMemoryEventJournal {
    max_entries: usize,
    next_seq: AtomicU64,
    entries: RwLock<BTreeMap<u64, JournalEntry>>,
    id_to_seq: RwLock<HashMap<String, u64>>,
    acks: RwLock<HashSet<(String, String)>>,
}

impl Default for InMemoryEventJournal {
    fn default() -> Self {
        Self::new(10_000)
    }
}

impl InMemoryEventJournal {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            next_seq: AtomicU64::new(1),
            entries: RwLock::new(BTreeMap::new()),
            id_to_seq: RwLock::new(HashMap::new()),
            acks: RwLock::new(HashSet::new()),
        }
    }
}

#[async_trait]
impl PersistentEventJournal for InMemoryEventJournal {
    async fn append(&self, mut event: UeeEvent<Value>, ttl_seconds: Option<u64>) -> Result<u64, UeeError> {
        {
            let id_map = self.id_to_seq.read().expect("journal id_to_seq lock poisoned");
            if let Some(&existing_seq) = id_map.get(&event.event_id) {
                return Ok(existing_seq);
            }
        }

        let mut id_map = self.id_to_seq.write().expect("journal id_to_seq lock poisoned");
        if let Some(&existing_seq) = id_map.get(&event.event_id) {
            return Ok(existing_seq);
        }

        let seq = self.next_seq.fetch_add(1, Ordering::SeqCst);
        event.delivery.sequence = Some(seq);
        let now = current_epoch_secs();
        let entry = JournalEntry {
            sequence: seq,
            event: event.clone(),
            created_at_epoch_secs: now,
            expires_at_epoch_secs: ttl_seconds.map(|ttl| now.saturating_add(ttl)),
        };

        let mut entries = self.entries.write().expect("journal entries lock poisoned");
        if entries.len() >= self.max_entries {
            if let Some((&oldest_seq, oldest_entry)) = entries.iter().next() {
                let oldest_id = oldest_entry.event.event_id.clone();
                entries.remove(&oldest_seq);
                id_map.remove(&oldest_id);
            }
        }
        id_map.insert(event.event_id, seq);
        entries.insert(seq, entry);
        Ok(seq)
    }

    async fn acknowledge(&self, subscriber_id: &str, event_id: &str) -> Result<(), UeeError> {
        self.acks
            .write()
            .expect("journal acks lock poisoned")
            .insert((subscriber_id.to_string(), event_id.to_string()));
        Ok(())
    }

    async fn is_acknowledged(&self, subscriber_id: &str, event_id: &str) -> Result<bool, UeeError> {
        Ok(self
            .acks
            .read()
            .expect("journal acks lock poisoned")
            .contains(&(subscriber_id.to_string(), event_id.to_string())))
    }

    async fn replay(
        &self,
        subscriber_id: &str,
        from_sequence: Option<u64>,
        limit: usize,
    ) -> Result<Vec<JournalEntry>, UeeError> {
        let now = current_epoch_secs();
        let start = from_sequence.unwrap_or(1);
        let entries = self.entries.read().expect("journal entries lock poisoned");
        let acks = self.acks.read().expect("journal acks lock poisoned");

        let replayed = entries
            .range(start..)
            .map(|(_, entry)| entry)
            .filter(|entry| {
                let expired = entry
                    .expires_at_epoch_secs
                    .is_some_and(|exp| exp <= now);
                let acked = acks.contains(&(subscriber_id.to_string(), entry.event.event_id.clone()));
                !expired && !acked
            })
            .take(limit)
            .cloned()
            .collect();

        Ok(replayed)
    }

    async fn purge_expired(&self) -> Result<usize, UeeError> {
        let now = current_epoch_secs();
        let mut entries = self.entries.write().expect("journal entries lock poisoned");
        let mut id_map = self.id_to_seq.write().expect("journal id_to_seq lock poisoned");

        let expired_seqs: Vec<(u64, String)> = entries
            .iter()
            .filter(|(_, e)| e.expires_at_epoch_secs.is_some_and(|exp| exp <= now))
            .map(|(&seq, e)| (seq, e.event.event_id.clone()))
            .collect();

        let removed = expired_seqs.len();
        for (seq, event_id) in expired_seqs {
            entries.remove(&seq);
            id_map.remove(&event_id);
        }
        Ok(removed)
    }

    async fn latest_sequence(&self) -> Result<u64, UeeError> {
        Ok(self
            .entries
            .read()
            .expect("journal entries lock poisoned")
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0))
    }
}
