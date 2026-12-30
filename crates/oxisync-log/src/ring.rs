//! Thread-safe bounded live log ring buffer and memory telemetry snapshots
//! (SyncTrayzor-compatible live log viewer and memory logger backend).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use log::{Level, LevelFilter};

/// Returns the current Unix epoch time in milliseconds.
#[must_use]
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A single structured entry stored in [`LiveLogBuffer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// Unix epoch timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Log severity.
    pub level: Level,
    /// Module target / subsystem name.
    pub target: String,
    /// Optional context tag (e.g. session ID, folder ID, or peer ID).
    pub context: Option<String>,
    /// Redacted message body.
    pub message: String,
}

/// Query filter for retrieving entries from [`LiveLogBuffer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLogFilter {
    /// Minimum severity to include (inclusive; `LevelFilter::Off` returns none).
    pub min_level: LevelFilter,
    /// Optional module/subsystem target prefix (e.g. `"oxisync_net"`).
    pub target_prefix: Option<String>,
    /// Optional case-insensitive substring matched against message, target, or context.
    pub contains: Option<String>,
}

impl Default for LiveLogFilter {
    fn default() -> Self {
        Self {
            min_level: LevelFilter::Trace,
            target_prefix: None,
            contains: None,
        }
    }
}

impl LiveLogFilter {
    /// Returns `true` if `entry` matches this filter.
    #[must_use]
    pub fn matches(&self, entry: &LogEntry) -> bool {
        if entry.level > self.min_level {
            return false;
        }
        if let Some(prefix) = &self.target_prefix
            && !prefix.is_empty()
            && !entry.target.starts_with(prefix.as_str())
        {
            return false;
        }
        if let Some(needle) = &self.contains
            && !needle.is_empty()
        {
            let needle_lower = needle.to_ascii_lowercase();
            let in_msg = entry.message.to_ascii_lowercase().contains(&needle_lower);
            let in_target = entry.target.to_ascii_lowercase().contains(&needle_lower);
            let in_ctx = entry
                .context
                .as_deref()
                .is_some_and(|c| c.to_ascii_lowercase().contains(&needle_lower));
            if !in_msg && !in_target && !in_ctx {
                return false;
            }
        }
        true
    }
}

/// Snapshot of process memory and connection telemetry for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryTelemetrySnapshot {
    /// Unix epoch timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Resident set size (RSS) in bytes.
    pub rss_bytes: u64,
    /// Currently open file handles / descriptors.
    pub open_files: u32,
    /// Currently active BEP / relay peer connections.
    pub active_connections: u32,
}

impl MemoryTelemetrySnapshot {
    /// Formats this telemetry snapshot as a structured diagnostic log message.
    #[must_use]
    pub fn to_log_message(&self) -> String {
        let rss_mib = self.rss_bytes / (1024 * 1024);
        format!(
            "telemetry rss_bytes={} rss_mib={} open_files={} active_connections={}",
            self.rss_bytes, rss_mib, self.open_files, self.active_connections
        )
    }
}

#[derive(Debug)]
struct Inner {
    capacity: usize,
    entries: VecDeque<LogEntry>,
}

/// Thread-safe bounded ring buffer for live log inspection in Web-UI, tray,
/// desktop GUI, TUI, and Android diagnostics.
#[derive(Debug, Clone)]
pub struct LiveLogBuffer {
    inner: Arc<Mutex<Inner>>,
}

impl LiveLogBuffer {
    /// Creates a new ring buffer holding at most `capacity` entries (clamped to at least `1`).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                capacity: cap,
                entries: VecDeque::with_capacity(cap),
            })),
        }
    }

    /// Maximum number of retained entries.
    #[must_use]
    pub fn capacity(&self) -> usize {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.capacity
    }

    /// Current number of stored entries.
    #[must_use]
    pub fn len(&self) -> usize {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.entries.len()
    }

    /// Returns `true` if no entries are currently stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Appends an entry, evicting the oldest entry when full.
    pub fn push(&self, entry: LogEntry) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.entries.len() >= guard.capacity {
            let _ = guard.entries.pop_front();
        }
        guard.entries.push_back(entry);
    }

    /// Records a [`MemoryTelemetrySnapshot`] as an `Info` entry in this buffer.
    pub fn record_telemetry(&self, snapshot: MemoryTelemetrySnapshot) {
        self.push(LogEntry {
            timestamp_ms: snapshot.timestamp_ms,
            level: Level::Info,
            target: "oxisync_log::telemetry".to_owned(),
            context: Some("memory".to_owned()),
            message: snapshot.to_log_message(),
        });
    }

    /// Returns a snapshot of all retained entries in chronological order.
    #[must_use]
    pub fn snapshot(&self) -> Vec<LogEntry> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.entries.iter().cloned().collect()
    }

    /// Returns all retained entries matching `filter` in chronological order.
    #[must_use]
    pub fn query(&self, filter: &LiveLogFilter) -> Vec<LogEntry> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .entries
            .iter()
            .filter(|entry| filter.matches(entry))
            .cloned()
            .collect()
    }

    /// Clears all stored entries.
    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.entries.clear();
    }
}
