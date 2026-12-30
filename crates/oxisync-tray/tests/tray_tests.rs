//! Tests for `oxisync-tray`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use oxisync_log::{LiveLogBuffer, MemoryTelemetrySnapshot};
use oxisync_tray::{
    AutostartSpec, ConflictPreview, TrayConfig, TrayController, TrayNotification, TrayStatus,
};

#[test]
fn metered_pause_respects_manual_pause_precedence() {
    let mut ctrl = TrayController::new(TrayConfig::default());
    assert!(!ctrl.is_paused());

    ctrl.on_network_metered(true);
    assert!(ctrl.is_paused());
    assert_eq!(ctrl.status, TrayStatus::PausedMetered);
    assert_eq!(
        ctrl.drain_notifications(),
        vec![TrayNotification::MeteredPaused]
    );

    // User manually pauses while metered; leaving metered must keep manual pause active.
    ctrl.set_manual_pause(true);
    ctrl.on_network_metered(false);
    assert!(ctrl.is_paused());
    assert_eq!(ctrl.status, TrayStatus::PausedManual);
    assert!(ctrl.drain_notifications().is_empty());

    ctrl.set_manual_pause(false);
    assert!(!ctrl.is_paused());
    assert_eq!(ctrl.status, TrayStatus::Idle);
    assert!(ctrl.status.tooltip().contains("Up to date"));
}

#[test]
fn conflict_preview_builds_compact_diff() {
    let preview = ConflictPreview::build(
        "doc.sync-conflict-20261230-050000-ABCDEFG.txt",
        "line1\nold\nline3\n",
        "line1\nnew\nline3\n",
        20,
    );
    assert_eq!(
        preview.diff_lines,
        vec!["  line1", "- old", "+ new", "  line3"]
    );
}

#[test]
fn autostart_specs_and_memory_telemetry_logging() {
    let desktop = AutostartSpec::linux_desktop("/usr/bin/oxisync", true);
    assert!(desktop.contains("Exec=/usr/bin/oxisync --minimized"));
    assert!(
        AutostartSpec::macos_launch_agent("/usr/local/bin/oxisync").contains("dev.oxisync.agent")
    );
    assert!(AutostartSpec::windows_run_value("C:\\oxisync.exe", true).contains("--minimized"));

    let logs = LiveLogBuffer::new(4);
    let ctrl = TrayController::new(TrayConfig::default());
    ctrl.log_memory_telemetry(
        &logs,
        MemoryTelemetrySnapshot {
            timestamp_ms: 10,
            rss_bytes: 24 * 1024 * 1024,
            open_files: 12,
            active_connections: 2,
        },
    );
    assert_eq!(logs.len(), 1);
    assert!(logs.snapshot()[0].message.contains("rss_mib=24"));
}
