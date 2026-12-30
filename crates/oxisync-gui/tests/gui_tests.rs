//! Headless `egui::Context` render tests covering all four tabs of `oxisync-gui`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use egui::Context;
use oxisync_config::{Config, FolderConfig};
use oxisync_gui::{GuiTab, OxiSyncGuiApp};
use oxisync_identity::DeviceId;
use oxisync_log::{Level, LiveLogBuffer, LogEntry};
use oxisync_tray::{ConflictPreview, TrayConfig, TrayController};

#[test]
fn gui_renders_all_tabs_headlessly() {
    let logs = LiveLogBuffer::new(16);
    logs.push(LogEntry {
        timestamp_ms: 1,
        level: Level::Info,
        target: "oxisync_engine".to_owned(),
        context: None,
        message: "sync active".to_owned(),
    });
    let cfg = Config {
        folders: vec![FolderConfig {
            id: "f1".to_owned(),
            label: "Photos".to_owned(),
            path: "/srv/photos".to_owned(),
            ..FolderConfig::default()
        }],
        ..Config::default()
    };

    let mut app = OxiSyncGuiApp::new(
        DeviceId::from_bytes([0x22; 32]),
        cfg,
        logs,
        TrayController::new(TrayConfig::default()),
    );
    app.conflicts.push(ConflictPreview::build(
        "a.sync-conflict.txt",
        "old",
        "new",
        10,
    ));

    let ctx = Context::default();
    for tab in [
        GuiTab::Dashboard,
        GuiTab::LiveLogs,
        GuiTab::Conflicts,
        GuiTab::Settings,
    ] {
        app.active_tab = tab;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.render_ui(ui);
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
