//! Syncthing-compatible `/rest/events` ring buffer with async long-polling wakeup.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;

/// Single event emitted on `/rest/events`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncthingEvent {
    /// Strictly increasing 1-based event identifier.
    pub id: u64,
    /// Global event identifier (matches `id` in single-node mode).
    #[serde(rename = "globalID")]
    pub global_id: u64,
    /// RFC 3339 / millisecond Unix timestamp string.
    pub time: String,
    /// Event kind (e.g. `"StateChanged"`, `"FolderScanProgress"`, `"ConfigSaved"`).
    #[serde(rename = "type")]
    pub event_type: String,
    /// Event-specific JSON payload.
    pub data: Value,
}

struct BusInner {
    next_id: u64,
    capacity: usize,
    events: VecDeque<SyncthingEvent>,
}

/// Thread-safe event bus backing `/rest/events?since=<id>&limit=<n>&timeout=<s>`.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<Mutex<BusInner>>,
    notify: Arc<Notify>,
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus").finish_non_exhaustive()
    }
}

impl EventBus {
    /// Creates an event bus retaining up to `capacity` recent events.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16);
        Self {
            inner: Arc::new(Mutex::new(BusInner {
                next_id: 1,
                capacity: cap,
                events: VecDeque::with_capacity(cap),
            })),
            notify: Arc::new(Notify::new()),
        }
    }

    /// Appends a new event and wakes all waiting long-poll subscribers.
    pub fn publish(&self, event_type: &str, data: Value) -> SyncthingEvent {
        let event = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let id = guard.next_id;
            guard.next_id = guard.next_id.saturating_add(1);
            let ev = SyncthingEvent {
                id,
                global_id: id,
                time: oxisync_log::format_utc_timestamp(std::time::SystemTime::now()),
                event_type: event_type.to_owned(),
                data,
            };
            if guard.events.len() >= guard.capacity {
                let _ = guard.events.pop_front();
            }
            guard.events.push_back(ev.clone());
            ev
        };
        self.notify.notify_waiters();
        event
    }

    /// Returns events with `id > since` (at most `limit`), optionally waiting up to `timeout`.
    pub async fn wait_since(
        &self,
        since: u64,
        limit: usize,
        timeout: Duration,
    ) -> Vec<SyncthingEvent> {
        let immediate = self.since(since, limit);
        if !immediate.is_empty() || timeout.is_zero() {
            return immediate;
        }
        let notified = self.notify.notified();
        let _ = tokio::time::timeout(timeout, notified).await;
        self.since(since, limit)
    }

    /// Synchronously retrieves events with `id > since`.
    #[must_use]
    pub fn since(&self, since: u64, limit: usize) -> Vec<SyncthingEvent> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .events
            .iter()
            .filter(|e| e.id > since)
            .take(limit)
            .cloned()
            .collect()
    }
}
