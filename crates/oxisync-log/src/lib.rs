//! Logging backend (behind the `log` facade), live ring buffer, memory
//! telemetry, and tamper-evident BLAKE3 hash-chained audit log for OxiSync.

#![forbid(unsafe_code)]

mod audit;
mod filter;
mod redact;
mod ring;
mod rotation;

use std::cell::RefCell;
use std::fmt;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub use audit::{
    AuditEntry, AuditError, AuditEventKind, AuditLog, AuditVerifyReport, AuditWriter,
    GENESIS_PREV_HASH, verify_audit_chain, verify_audit_file,
};
pub use filter::LogFilter;
pub use log::{Level, LevelFilter};
pub use redact::{REDACTED_PLACEHOLDER, Redacted, Redactor};
pub use ring::{LiveLogBuffer, LiveLogFilter, LogEntry, MemoryTelemetrySnapshot, now_unix_ms};
pub use rotation::{FileRotationConfig, RotatingFileSink};

thread_local! {
    static SESSION_ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

struct SessionGuard {
    previous: Option<String>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let prev = self.previous.take();
        SESSION_ID.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

/// Errors returned by logging and rotation operations.
#[derive(Debug)]
pub enum LogError {
    /// Invalid `OXISYNC_LOG` filter specification.
    InvalidFilter(String),
    /// Invalid file rotation configuration.
    InvalidConfig(String),
    /// Underlying I/O error.
    Io(io::Error),
    /// Global `log` logger was already initialized.
    AlreadyInitialized,
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFilter(msg) => write!(f, "invalid log filter: {msg}"),
            Self::InvalidConfig(msg) => write!(f, "invalid log config: {msg}"),
            Self::Io(err) => write!(f, "log I/O error: {err}"),
            Self::AlreadyInitialized => f.write_str("global logger already initialized"),
        }
    }
}

impl std::error::Error for LogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for LogError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Formats a [`SystemTime`] as an RFC 3339 / ISO-8601 UTC timestamp with
/// millisecond precision (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
#[must_use]
pub fn format_utc_timestamp(time: SystemTime) -> String {
    let dur = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();

    let secs_of_day = total_secs % 86_400;
    let days_since_epoch = i64::try_from(total_secs / 86_400).unwrap_or(0);

    let (year, month, day) = civil_from_days(days_since_epoch);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Converts days since `1970-01-01` into proleptic Gregorian `(year, month, day)`
/// (Howard Hinnant's algorithm, pure integer arithmetic).
const fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// Executes `f` with the given `session_id` bound to the current thread's
/// logging context, restoring the previous context on exit (including unwinds).
pub fn with_session_id<R>(session_id: impl Into<String>, f: impl FnOnce() -> R) -> R {
    let next = session_id.into();
    let previous = SESSION_ID.with(|cell| cell.borrow_mut().replace(next));
    let _guard = SessionGuard { previous };
    f()
}

/// Returns the `session_id` currently bound to this thread, if any.
#[must_use]
pub fn current_session_id() -> Option<String> {
    SESSION_ID.with(|cell| cell.borrow().clone())
}

/// A single captured log record for tests and QA evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedRecord {
    /// Log severity.
    pub level: Level,
    /// Module target.
    pub target: String,
    /// Redacted message body.
    pub message: String,
    /// Bound session ID, if any.
    pub session_id: Option<String>,
    /// Fully formatted UTC log line.
    pub formatted: String,
}

/// Thread-safe in-memory log sink for deterministic tests and QA evidence.
#[derive(Debug, Default, Clone)]
pub struct MemoryCapture {
    records: Arc<Mutex<Vec<CapturedRecord>>>,
}

impl MemoryCapture {
    /// Creates an empty in-memory capture sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&self, record: CapturedRecord) {
        if let Ok(mut guard) = self.records.lock() {
            guard.push(record);
        }
    }

    /// Returns a snapshot of all captured records.
    #[must_use]
    pub fn records(&self) -> Vec<CapturedRecord> {
        self.records
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Clears all captured records.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.records.lock() {
            guard.clear();
        }
    }

    /// Returns `true` if `needle` appears in any captured record's message or formatted line.
    #[must_use]
    pub fn contains_text(&self, needle: &str) -> bool {
        self.records
            .lock()
            .map(|guard| {
                guard
                    .iter()
                    .any(|r| r.message.contains(needle) || r.formatted.contains(needle))
            })
            .unwrap_or(false)
    }
}

/// Configuration for [`OxiLogger`].
#[derive(Debug, Clone)]
pub struct LogConfig {
    /// Module level filter.
    pub filter: LogFilter,
    /// Whether to write formatted lines to `stderr`.
    pub write_stderr: bool,
    /// Optional size-rotating file sink configuration.
    pub file_rotation: Option<FileRotationConfig>,
    /// Optional in-memory capture sink (for tests and QA evidence).
    pub memory_capture: Option<MemoryCapture>,
    /// Optional bounded live ring buffer for UI log viewers.
    pub live_buffer: Option<LiveLogBuffer>,
    /// Redactor applied to all log messages.
    pub redactor: Redactor,
}

/// OxiSync logging backend implementing [`log::Log`].
pub struct OxiLogger {
    filter: LogFilter,
    write_stderr: bool,
    file_sink: Option<Mutex<RotatingFileSink>>,
    memory_capture: Option<MemoryCapture>,
    live_buffer: Option<LiveLogBuffer>,
    redactor: Redactor,
}

impl OxiLogger {
    /// Builds a logger instance without installing it globally (useful for isolated unit tests).
    ///
    /// # Errors
    /// Returns [`LogError`] if the optional rotating file sink cannot be opened.
    pub fn new(config: LogConfig) -> Result<Self, LogError> {
        let file_sink = match config.file_rotation {
            Some(rot) => Some(Mutex::new(RotatingFileSink::new(rot)?)),
            None => None,
        };

        Ok(Self {
            filter: config.filter,
            write_stderr: config.write_stderr,
            file_sink,
            memory_capture: config.memory_capture,
            live_buffer: config.live_buffer,
            redactor: config.redactor,
        })
    }

    /// Installs this logger as the global `log` backend.
    ///
    /// # Errors
    /// Returns [`LogError::AlreadyInitialized`] if a global logger is already set.
    pub fn install(self) -> Result<(), LogError> {
        let max_level = self.filter.max_level();
        let boxed: Box<dyn log::Log> = Box::new(self);
        log::set_boxed_logger(boxed).map_err(|_| LogError::AlreadyInitialized)?;
        log::set_max_level(max_level);
        Ok(())
    }
}

impl log::Log for OxiLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.filter.enabled(metadata.target(), metadata.level())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }

        let now = SystemTime::now();
        let ts = format_utc_timestamp(now);
        let timestamp_ms = now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let level = record.level();
        let target = self.redactor.redact(record.target());
        let current_thread = std::thread::current();
        let thread_name = self
            .redactor
            .redact(current_thread.name().unwrap_or("unnamed"));
        let session_id = current_session_id().map(|sid| self.redactor.redact(&sid));
        let raw_msg = record.args().to_string();
        let message = self.redactor.redact(&raw_msg);

        let formatted = match &session_id {
            Some(sid) => {
                format!("{ts} {level:<5} [{thread_name}] [{target}] [session={sid}] {message}")
            }
            None => format!("{ts} {level:<5} [{thread_name}] [{target}] {message}"),
        };

        if self.write_stderr {
            let mut stderr = io::stderr().lock();
            let _ = writeln!(stderr, "{formatted}");
        }

        if let Some(sink_mutex) = &self.file_sink
            && let Ok(mut sink) = sink_mutex.lock()
        {
            let _ = sink.write_line(&formatted);
        }

        if let Some(buffer) = &self.live_buffer {
            buffer.push(LogEntry {
                timestamp_ms,
                level,
                target: target.clone(),
                context: session_id.clone(),
                message: message.clone(),
            });
        }

        if let Some(capture) = &self.memory_capture {
            capture.push(CapturedRecord {
                level,
                target,
                message,
                session_id,
                formatted,
            });
        }
    }

    fn flush(&self) {
        if self.write_stderr {
            let _ = io::stderr().flush();
        }
        if let Some(sink_mutex) = &self.file_sink
            && let Ok(mut sink) = sink_mutex.lock()
        {
            let _ = sink.flush();
        }
    }
}
