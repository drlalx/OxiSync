//! Integration tests for `oxisync-log`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::Cursor;
use std::time::{Duration, UNIX_EPOCH};

use log::Log;
use oxisync_log::{
    AuditEventKind, AuditWriter, FileRotationConfig, GENESIS_PREV_HASH, Level, LevelFilter,
    LiveLogBuffer, LiveLogFilter, LogConfig, LogEntry, LogFilter, MemoryCapture,
    MemoryTelemetrySnapshot, OxiLogger, REDACTED_PLACEHOLDER, Redacted, Redactor, RotatingFileSink,
    format_utc_timestamp, verify_audit_chain, with_session_id,
};

#[test]
fn filter_parses_longest_prefix_and_rejects_bad_levels() {
    let filter = LogFilter::parse("warn,oxisync_net=debug,oxisync_net::tls=trace").unwrap();
    assert!(!filter.enabled("oxisync_proto", Level::Info));
    assert!(filter.enabled("oxisync_proto", Level::Warn));
    assert!(filter.enabled("oxisync_net", Level::Debug));
    assert!(!filter.enabled("oxisync_net", Level::Trace));
    assert!(filter.enabled("oxisync_net::tls", Level::Trace));
    assert!(!filter.enabled("oxisync_network", Level::Info));
    assert_eq!(filter.max_level(), LevelFilter::Trace);

    assert!(LogFilter::parse("verbose").is_err());
    assert!(LogFilter::parse("=debug").is_err());
}

#[test]
fn redactor_scrubs_secrets_and_key_value_patterns() {
    let mut redactor = Redactor::new();
    redactor.register_secret("super-secret-api-key-123");
    let out = redactor.redact("apikey=super-secret-api-key-123 password=hunter2 token: abcdef");
    assert!(!out.contains("super-secret-api-key-123"));
    assert!(!out.contains("hunter2"));
    assert!(!out.contains("abcdef"));
    assert!(out.contains(REDACTED_PLACEHOLDER));

    let wrapped = Redacted::new("my-pass");
    assert_eq!(format!("{wrapped}"), REDACTED_PLACEHOLDER);
    assert_eq!(format!("{wrapped:?}"), REDACTED_PLACEHOLDER);
    assert_eq!(*wrapped.expose(), "my-pass");
}

#[test]
fn rotating_file_sink_rotates_on_size_limit() {
    let dir = std::env::temp_dir().join(format!("oxisync-log-rot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let log_path = dir.join("oxisync.log");
    let mut sink = RotatingFileSink::new(FileRotationConfig {
        path: log_path.clone(),
        max_size_bytes: 32,
        max_files: 2,
    })
    .unwrap();
    sink.write_line("line-1-01234567890123456789").unwrap();
    sink.write_line("line-2-01234567890123456789").unwrap();
    sink.write_line("line-3-01234567890123456789").unwrap();
    assert!(log_path.exists());
    assert!(dir.join("oxisync.log.1").exists());
    assert!(dir.join("oxisync.log.2").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_chain_verifies_and_detects_tampering() {
    let mut buf = Vec::new();
    let mut writer = AuditWriter::new(&mut buf, Redactor::new(), 1, GENESIS_PREV_HASH.to_owned());
    writer
        .append(
            AuditEventKind::DaemonStarted,
            "local",
            None,
            "oxisync started api_key=secret123",
        )
        .unwrap();
    writer
        .append(
            AuditEventKind::SessionStarted,
            "PEER-1",
            Some("sess-42"),
            "connected",
        )
        .unwrap();

    let text = String::from_utf8(buf).unwrap();
    assert!(!text.contains("secret123"));
    let report = verify_audit_chain(Cursor::new(text.as_bytes())).unwrap();
    assert_eq!(report.entry_count, 2);

    let tampered = text.replace("connected", "tampered!");
    assert!(verify_audit_chain(Cursor::new(tampered.as_bytes())).is_err());
}

#[test]
fn live_log_buffer_evicts_oldest_and_filters() {
    let buf = LiveLogBuffer::new(3);
    assert!(buf.is_empty());
    assert_eq!(buf.capacity(), 3);

    for (i, (level, target, msg)) in [
        (Level::Debug, "oxisync_net", "debug handshake"),
        (Level::Info, "oxisync_engine", "folder synced"),
        (Level::Warn, "oxisync_net::tls", "slow peer"),
        (Level::Error, "oxisync_fs", "permission denied"),
    ]
    .into_iter()
    .enumerate()
    {
        buf.push(LogEntry {
            timestamp_ms: i as u64,
            level,
            target: target.to_owned(),
            context: Some("ctx".to_owned()),
            message: msg.to_owned(),
        });
    }

    assert_eq!(buf.len(), 3);
    let all = buf.snapshot();
    assert_eq!(all[0].message, "folder synced");
    assert_eq!(all[2].message, "permission denied");

    let warns = buf.query(&LiveLogFilter {
        min_level: LevelFilter::Warn,
        target_prefix: Some("oxisync_net".to_owned()),
        contains: Some("SLOW".to_owned()),
    });
    assert_eq!(warns.len(), 1);
    assert_eq!(warns[0].message, "slow peer");

    buf.record_telemetry(MemoryTelemetrySnapshot {
        timestamp_ms: 99,
        rss_bytes: 12 * 1024 * 1024,
        open_files: 17,
        active_connections: 3,
    });
    let latest = buf.snapshot().pop().unwrap();
    assert!(latest.message.contains("rss_mib=12"));
    assert!(latest.message.contains("open_files=17"));
    assert!(latest.message.contains("active_connections=3"));
}

#[test]
fn logger_writes_to_live_buffer_and_memory_capture_with_redaction() {
    let capture = MemoryCapture::new();
    let ring = LiveLogBuffer::new(8);
    let logger = OxiLogger::new(LogConfig {
        filter: LogFilter::parse("debug").unwrap(),
        write_stderr: false,
        file_rotation: None,
        memory_capture: Some(capture.clone()),
        live_buffer: Some(ring.clone()),
        redactor: Redactor::new(),
    })
    .unwrap();

    with_session_id("sess-9", || {
        let record = log::Record::builder()
            .args(format_args!("auth password=topsecret"))
            .level(Level::Info)
            .target("oxisync_api")
            .build();
        logger.log(&record);
    });

    assert!(capture.contains_text(REDACTED_PLACEHOLDER));
    assert!(!capture.contains_text("topsecret"));
    assert_eq!(ring.len(), 1);
    let entry = &ring.snapshot()[0];
    assert_eq!(entry.context.as_deref(), Some("sess-9"));
    assert!(!entry.message.contains("topsecret"));
}

#[test]
fn timestamp_formatting_matches_epoch() {
    assert_eq!(
        format_utc_timestamp(UNIX_EPOCH + Duration::from_millis(123)),
        "1970-01-01T00:00:00.123Z"
    );
}
