//! Append-only JSON-Lines audit log with a BLAKE3 hash chain (`doc/QA.md` §8).

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use crate::{Redactor, format_utc_timestamp};

/// Genesis `prev_hash` for the first entry of an audit log chain (64 hex zeros).
pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Security-relevant audit event categories (`doc/QA.md` §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditEventKind {
    /// Pairing flow initiated.
    PairingStarted,
    /// Pairing completed and peer trusted.
    PairingSucceeded,
    /// Pairing failed or rejected.
    PairingFailed,
    /// Unattended login succeeded.
    LoginSucceeded,
    /// Unattended login failed.
    LoginFailed,
    /// Remote session established.
    SessionStarted,
    /// Remote session closed.
    SessionEnded,
    /// Peer permissions modified.
    PermissionChanged,
    /// Explicit plaintext mode enabled.
    PlaintextEnabled,
    /// File transfer started.
    FileTransferStarted,
    /// File transfer finished.
    FileTransferCompleted,
    /// Host daemon process started.
    DaemonStarted,
    /// Host daemon process stopped.
    DaemonStopped,
}

impl AuditEventKind {
    const fn as_str(&self) -> &'static str {
        match self {
            Self::PairingStarted => "pairing_started",
            Self::PairingSucceeded => "pairing_succeeded",
            Self::PairingFailed => "pairing_failed",
            Self::LoginSucceeded => "login_succeeded",
            Self::LoginFailed => "login_failed",
            Self::SessionStarted => "session_started",
            Self::SessionEnded => "session_ended",
            Self::PermissionChanged => "permission_changed",
            Self::PlaintextEnabled => "plaintext_enabled",
            Self::FileTransferStarted => "file_transfer_started",
            Self::FileTransferCompleted => "file_transfer_completed",
            Self::DaemonStarted => "daemon_started",
            Self::DaemonStopped => "daemon_stopped",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "pairing_started" => Some(Self::PairingStarted),
            "pairing_succeeded" => Some(Self::PairingSucceeded),
            "pairing_failed" => Some(Self::PairingFailed),
            "login_succeeded" => Some(Self::LoginSucceeded),
            "login_failed" => Some(Self::LoginFailed),
            "session_started" => Some(Self::SessionStarted),
            "session_ended" => Some(Self::SessionEnded),
            "permission_changed" => Some(Self::PermissionChanged),
            "plaintext_enabled" => Some(Self::PlaintextEnabled),
            "file_transfer_started" => Some(Self::FileTransferStarted),
            "file_transfer_completed" => Some(Self::FileTransferCompleted),
            "daemon_started" => Some(Self::DaemonStarted),
            "daemon_stopped" => Some(Self::DaemonStopped),
            _ => None,
        }
    }
}

/// A single entry in the append-only BLAKE3 hash-chained audit log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// 1-based strictly monotonic sequence number.
    pub seq: u64,
    /// UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
    pub timestamp_utc: String,
    /// Security event category.
    pub kind: AuditEventKind,
    /// Actor identifier (e.g. peer Device-ID or `"local"`).
    pub actor: String,
    /// Optional session identifier.
    pub session_id: Option<String>,
    /// Redacted human-readable event detail.
    pub detail: String,
    /// Lowercase hex BLAKE3 hash of the previous entry (or [`GENESIS_PREV_HASH`]).
    pub prev_hash: String,
    /// Lowercase hex BLAKE3 hash of this entry.
    pub hash: String,
}

/// Errors returned when appending to or verifying an audit log.
#[derive(Debug)]
pub enum AuditError {
    /// Underlying I/O error.
    Io(io::Error),
    /// Malformed JSON line at 1-based `line`.
    MalformedLine {
        /// 1-based line number.
        line: usize,
        /// Reason for parse failure.
        reason: String,
    },
    /// Sequence number mismatch at 1-based `line`.
    SequenceMismatch {
        /// 1-based line number.
        line: usize,
        /// Expected sequence number.
        expected: u64,
        /// Actual sequence number found.
        actual: u64,
    },
    /// `prev_hash` chain link broken at 1-based `line`.
    BrokenChain {
        /// 1-based line number.
        line: usize,
        /// Expected `prev_hash`.
        expected: String,
        /// Actual `prev_hash` found.
        actual: String,
    },
    /// Entry `hash` does not match recomputed BLAKE3 digest at 1-based `line`.
    HashMismatch {
        /// 1-based line number.
        line: usize,
        /// Expected recomputed hash.
        expected: String,
        /// Stored hash found in entry.
        actual: String,
    },
    /// Audit log file is already opened for writing by another handle or process.
    AlreadyLocked(PathBuf),
    /// Writer was poisoned by a previous I/O error; reopen and verify/repair before appending.
    Poisoned,
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "audit I/O error: {err}"),
            Self::MalformedLine { line, reason } => {
                write!(f, "audit log line {line} malformed: {reason}")
            }
            Self::SequenceMismatch {
                line,
                expected,
                actual,
            } => write!(
                f,
                "audit log line {line} sequence mismatch: expected {expected}, got {actual}"
            ),
            Self::BrokenChain {
                line,
                expected,
                actual,
            } => write!(
                f,
                "audit log line {line} broken chain: expected prev_hash {expected}, got {actual}"
            ),
            Self::HashMismatch {
                line,
                expected,
                actual,
            } => write!(
                f,
                "audit log line {line} hash mismatch: expected {expected}, got {actual}"
            ),
            Self::AlreadyLocked(path) => {
                write!(
                    f,
                    "audit log already locked for writing: {}",
                    path.display()
                )
            }
            Self::Poisoned => f.write_str(
                "audit log writer poisoned after a previous I/O error; reopen and verify before appending",
            ),
        }
    }
}

impl std::error::Error for AuditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for AuditError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Summary returned by [`verify_audit_chain`] / [`verify_audit_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditVerifyReport {
    /// Total verified entries in the chain.
    pub entry_count: u64,
    /// Hash of the final entry (or [`GENESIS_PREV_HASH`] if empty).
    pub tip_hash: String,
}

fn active_audit_locks() -> &'static Mutex<HashSet<PathBuf>> {
    static LOCKS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct ProcessPathLock {
    canonical_path: PathBuf,
}

impl ProcessPathLock {
    fn acquire(canonical_path: PathBuf) -> Result<Self, AuditError> {
        let mut guard = active_audit_locks()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.insert(canonical_path.clone()) {
            return Err(AuditError::AlreadyLocked(canonical_path));
        }
        Ok(Self { canonical_path })
    }
}

impl Drop for ProcessPathLock {
    fn drop(&mut self) {
        let mut guard = active_audit_locks()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(&self.canonical_path);
    }
}

/// Generic hash-chained audit writer over any [`Write`] sink.
///
/// If an underlying write or flush fails, the writer transitions to a poisoned
/// state and rejects all subsequent appends with [`AuditError::Poisoned`] so
/// no follow-up record can be concatenated onto a partial line.
pub struct AuditWriter<W: Write> {
    writer: W,
    redactor: Redactor,
    next_seq: u64,
    prev_hash: String,
    poisoned: bool,
}

impl<W: Write> fmt::Debug for AuditWriter<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuditWriter")
            .field("next_seq", &self.next_seq)
            .field("prev_hash", &self.prev_hash)
            .field("poisoned", &self.poisoned)
            .field("redactor", &self.redactor)
            .finish_non_exhaustive()
    }
}

impl<W: Write> AuditWriter<W> {
    /// Creates a new audit writer starting at `next_seq` and `prev_hash`.
    #[must_use]
    pub fn new(writer: W, redactor: Redactor, next_seq: u64, prev_hash: String) -> Self {
        Self {
            writer,
            redactor,
            next_seq,
            prev_hash,
            poisoned: false,
        }
    }

    /// Returns `true` if a previous I/O error poisoned this writer.
    #[must_use]
    pub const fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Appends a new security event, computing its BLAKE3 hash link and flushing.
    ///
    /// # Errors
    /// Returns [`AuditError::Poisoned`] if a previous write/flush failed, or
    /// [`AuditError::Io`] on write/flush failure.
    pub fn append(
        &mut self,
        kind: AuditEventKind,
        actor: impl AsRef<str>,
        session_id: Option<&str>,
        detail: impl AsRef<str>,
    ) -> Result<AuditEntry, AuditError> {
        if self.poisoned {
            return Err(AuditError::Poisoned);
        }

        let timestamp_utc = format_utc_timestamp(SystemTime::now());
        let actor_redacted = self.redactor.redact(actor.as_ref());
        let detail_redacted = self.redactor.redact(detail.as_ref());
        let session_owned = session_id.map(|s| self.redactor.redact(s));

        let seq = self.next_seq;
        let prev_hash = self.prev_hash.clone();
        let canonical = encode_canonical_payload(
            seq,
            &timestamp_utc,
            &kind,
            &actor_redacted,
            session_owned.as_deref(),
            &detail_redacted,
            &prev_hash,
        );
        let hash = blake3::hash(canonical.as_bytes()).to_hex().to_string();

        let line = format!("{canonical},\"hash\":\"{hash}\"}}\n");
        if let Err(err) = self
            .writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush())
        {
            self.poisoned = true;
            return Err(AuditError::Io(err));
        }

        self.next_seq = self.next_seq.saturating_add(1);
        self.prev_hash.clone_from(&hash);

        Ok(AuditEntry {
            seq,
            timestamp_utc,
            kind,
            actor: actor_redacted,
            session_id: session_owned,
            detail: detail_redacted,
            prev_hash,
            hash,
        })
    }
}

/// Append-only tamper-evident audit log backed by a JSON-Lines file.
///
/// Enforces exclusive write ownership both within the current process and
/// across OS processes via [`File::try_lock`].
pub struct AuditLog {
    inner: AuditWriter<File>,
    _process_lock: ProcessPathLock,
}

impl fmt::Debug for AuditLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuditLog")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl AuditLog {
    /// Opens an existing audit log (verifying its chain integrity first) or
    /// creates a new one at `path`, acquiring an exclusive write lock.
    ///
    /// # Errors
    /// Returns [`AuditError::AlreadyLocked`] if another handle/process holds
    /// the write lock, or [`AuditError`] if the existing log is tampered or
    /// cannot be opened.
    pub fn open(path: impl AsRef<Path>, redactor: Redactor) -> Result<Self, AuditError> {
        let path: PathBuf = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)?;

        let canonical_path = fs::canonicalize(&path).unwrap_or(path);
        let process_lock = ProcessPathLock::acquire(canonical_path.clone())?;

        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(AuditError::AlreadyLocked(canonical_path));
            }
            Err(TryLockError::Error(err)) => return Err(AuditError::Io(err)),
        }

        file.seek(SeekFrom::Start(0))?;
        let report = verify_audit_chain(BufReader::new(&file))?;
        file.seek(SeekFrom::End(0))?;

        Ok(Self {
            inner: AuditWriter::new(
                file,
                redactor,
                report.entry_count.saturating_add(1),
                report.tip_hash,
            ),
            _process_lock: process_lock,
        })
    }

    /// Returns `true` if a previous I/O error poisoned this audit log handle.
    #[must_use]
    pub const fn is_poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }

    /// Appends a new security event, computing its BLAKE3 hash link, flushing,
    /// and calling `sync_data()` so the record survives power loss or abrupt teardown.
    ///
    /// # Errors
    /// Returns [`AuditError::Poisoned`] if a previous write/flush/sync failed, or
    /// [`AuditError::Io`] on write/flush/sync failure.
    pub fn append(
        &mut self,
        kind: AuditEventKind,
        actor: impl AsRef<str>,
        session_id: Option<&str>,
        detail: impl AsRef<str>,
    ) -> Result<AuditEntry, AuditError> {
        let entry = self.inner.append(kind, actor, session_id, detail)?;
        if let Err(err) = self.inner.writer.sync_data() {
            self.inner.poisoned = true;
            return Err(AuditError::Io(err));
        }
        Ok(entry)
    }
}

/// Verifies an audit log JSON-Lines stream from `reader`.
///
/// # Errors
/// Returns [`AuditError`] on malformed JSON, sequence gap, broken `prev_hash`,
/// or BLAKE3 hash mismatch.
pub fn verify_audit_chain<R: BufRead>(reader: R) -> Result<AuditVerifyReport, AuditError> {
    let mut expected_seq = 1u64;
    let mut expected_prev = GENESIS_PREV_HASH.to_owned();
    let mut count = 0u64;

    for (idx, line_res) in reader.lines().enumerate() {
        let line_no = idx.saturating_add(1);
        let line = line_res?;
        let entry = parse_audit_line(&line, line_no)?;

        if entry.seq != expected_seq {
            return Err(AuditError::SequenceMismatch {
                line: line_no,
                expected: expected_seq,
                actual: entry.seq,
            });
        }
        if entry.prev_hash != expected_prev {
            return Err(AuditError::BrokenChain {
                line: line_no,
                expected: expected_prev,
                actual: entry.prev_hash,
            });
        }

        let canonical = encode_canonical_payload(
            entry.seq,
            &entry.timestamp_utc,
            &entry.kind,
            &entry.actor,
            entry.session_id.as_deref(),
            &entry.detail,
            &entry.prev_hash,
        );
        let recomputed = blake3::hash(canonical.as_bytes()).to_hex().to_string();
        if entry.hash != recomputed {
            return Err(AuditError::HashMismatch {
                line: line_no,
                expected: recomputed,
                actual: entry.hash,
            });
        }

        expected_prev = entry.hash;
        expected_seq = expected_seq.saturating_add(1);
        count = count.saturating_add(1);
    }

    Ok(AuditVerifyReport {
        entry_count: count,
        tip_hash: expected_prev,
    })
}

/// Verifies an audit log file at `path` (backing `oxisync audit verify`).
///
/// # Errors
/// Returns [`AuditError`] if the file cannot be read or fails chain verification.
pub fn verify_audit_file(path: impl AsRef<Path>) -> Result<AuditVerifyReport, AuditError> {
    let file = File::open(path.as_ref())?;
    verify_audit_chain(BufReader::new(file))
}

fn encode_canonical_payload(
    seq: u64,
    timestamp_utc: &str,
    kind: &AuditEventKind,
    actor: &str,
    session_id: Option<&str>,
    detail: &str,
    prev_hash: &str,
) -> String {
    let mut out = String::with_capacity(256);
    out.push_str("{\"seq\":");
    out.push_str(&seq.to_string());
    out.push_str(",\"timestamp_utc\":");
    push_json_string(&mut out, timestamp_utc);
    out.push_str(",\"kind\":");
    push_json_string(&mut out, kind.as_str());
    out.push_str(",\"actor\":");
    push_json_string(&mut out, actor);
    out.push_str(",\"session_id\":");
    match session_id {
        Some(sid) => push_json_string(&mut out, sid),
        None => out.push_str("null"),
    }
    out.push_str(",\"detail\":");
    push_json_string(&mut out, detail);
    out.push_str(",\"prev_hash\":");
    push_json_string(&mut out, prev_hash);
    out
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                let _ = fmt::Write::write_fmt(out, format_args!("\\u{code:04x}"));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Minimal strict JSON object parser for `AuditEntry` lines (zero dependencies,
/// `#![forbid(unsafe_code)]`, zero indexing/slicing).
struct JsonCursor<'a> {
    rest: &'a str,
    line: usize,
}

impl<'a> JsonCursor<'a> {
    const fn new(input: &'a str, line: usize) -> Self {
        Self { rest: input, line }
    }

    fn err(&self, reason: impl Into<String>) -> AuditError {
        AuditError::MalformedLine {
            line: self.line,
            reason: reason.into(),
        }
    }

    fn skip_ws(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t', '\r', '\n']);
    }

    fn expect_char(&mut self, expected: char) -> Result<(), AuditError> {
        self.skip_ws();
        if let Some(after) = self.rest.strip_prefix(expected) {
            self.rest = after;
            Ok(())
        } else {
            Err(self.err(format!("expected '{expected}'")))
        }
    }

    fn parse_u64(&mut self) -> Result<u64, AuditError> {
        self.skip_ws();
        let digits_len = self
            .rest
            .chars()
            .take_while(char::is_ascii_digit)
            .map(char::len_utf8)
            .sum::<usize>();
        if digits_len == 0 {
            return Err(self.err("expected unsigned integer"));
        }
        let Some((digits, tail)) = self.rest.split_at_checked(digits_len) else {
            return Err(self.err("invalid integer boundary"));
        };
        self.rest = tail;
        digits
            .parse::<u64>()
            .map_err(|_| self.err("integer overflow"))
    }

    fn parse_string(&mut self) -> Result<String, AuditError> {
        self.expect_char('"')?;
        let mut out = String::new();
        let mut chars = self.rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => {
                    self.rest = chars.as_str();
                    return Ok(out);
                }
                '\\' => {
                    let esc = chars.next().ok_or_else(|| self.err("truncated escape"))?;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'b' => out.push('\u{08}'),
                        'f' => out.push('\u{0C}'),
                        'u' => {
                            let mut hex = String::with_capacity(4);
                            for _ in 0..4 {
                                let h = chars
                                    .next()
                                    .ok_or_else(|| self.err("truncated \\u escape"))?;
                                hex.push(h);
                            }
                            let code = u32::from_str_radix(&hex, 16)
                                .map_err(|_| self.err("invalid hex in \\u escape"))?;
                            let decoded = char::from_u32(code)
                                .ok_or_else(|| self.err("invalid scalar in \\u escape"))?;
                            out.push(decoded);
                        }
                        other => {
                            return Err(self.err(format!("invalid escape '\\{other}'")));
                        }
                    }
                }
                c if (c as u32) < 0x20 => {
                    return Err(self.err("unescaped control character in string"));
                }
                c => out.push(c),
            }
        }
        Err(self.err("unterminated string"))
    }

    fn parse_opt_string(&mut self) -> Result<Option<String>, AuditError> {
        self.skip_ws();
        if let Some(after) = self.rest.strip_prefix("null") {
            self.rest = after;
            Ok(None)
        } else {
            self.parse_string().map(Some)
        }
    }
}

fn parse_audit_line(line: &str, line_no: usize) -> Result<AuditEntry, AuditError> {
    let mut cur = JsonCursor::new(line, line_no);
    cur.expect_char('{')?;

    let mut seq: Option<u64> = None;
    let mut timestamp_utc: Option<String> = None;
    let mut kind: Option<AuditEventKind> = None;
    let mut actor: Option<String> = None;
    let mut session_id: Option<Option<String>> = None;
    let mut detail: Option<String> = None;
    let mut prev_hash: Option<String> = None;
    let mut hash: Option<String> = None;

    let mut first = true;
    loop {
        cur.skip_ws();
        if let Some(after) = cur.rest.strip_prefix('}') {
            cur.rest = after;
            break;
        }
        if !first {
            cur.expect_char(',')?;
        }
        first = false;

        let key = cur.parse_string()?;
        cur.expect_char(':')?;
        match key.as_str() {
            "seq" => seq = Some(cur.parse_u64()?),
            "timestamp_utc" => timestamp_utc = Some(cur.parse_string()?),
            "kind" => {
                let raw = cur.parse_string()?;
                let parsed = AuditEventKind::from_str(&raw)
                    .ok_or_else(|| cur.err(format!("unknown audit event kind '{raw}'")))?;
                kind = Some(parsed);
            }
            "actor" => actor = Some(cur.parse_string()?),
            "session_id" => session_id = Some(cur.parse_opt_string()?),
            "detail" => detail = Some(cur.parse_string()?),
            "prev_hash" => prev_hash = Some(cur.parse_string()?),
            "hash" => hash = Some(cur.parse_string()?),
            other => return Err(cur.err(format!("unexpected field '{other}'"))),
        }
    }

    cur.skip_ws();
    if !cur.rest.is_empty() {
        return Err(cur.err("trailing characters after JSON object"));
    }

    Ok(AuditEntry {
        seq: seq.ok_or_else(|| cur.err("missing field 'seq'"))?,
        timestamp_utc: timestamp_utc.ok_or_else(|| cur.err("missing field 'timestamp_utc'"))?,
        kind: kind.ok_or_else(|| cur.err("missing field 'kind'"))?,
        actor: actor.ok_or_else(|| cur.err("missing field 'actor'"))?,
        session_id: session_id.ok_or_else(|| cur.err("missing field 'session_id'"))?,
        detail: detail.ok_or_else(|| cur.err("missing field 'detail'"))?,
        prev_hash: prev_hash.ok_or_else(|| cur.err("missing field 'prev_hash'"))?,
        hash: hash.ok_or_else(|| cur.err("missing field 'hash'"))?,
    })
}
