//! Headless `TestBackend` tests for `oxisync-tui`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crossterm::event::KeyCode;
use oxisync_config::{Config, FolderConfig};
use oxisync_identity::DeviceId;
use oxisync_log::{Level, LevelFilter, LiveLogBuffer, LogEntry};
use oxisync_tui::{TuiApp, TuiTab, render};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

#[test]
fn tui_renders_all_tabs_and_handles_keys() {
    let logs = LiveLogBuffer::new(16);
    logs.push(LogEntry {
        timestamp_ms: 1,
        level: Level::Info,
        target: "oxisync_net".to_owned(),
        context: None,
        message: "peer connected".to_owned(),
    });
    let cfg = Config {
        folders: vec![FolderConfig {
            id: "docs".to_owned(),
            label: "Documents".to_owned(),
            path: "/srv/docs".to_owned(),
            ..FolderConfig::default()
        }],
        ..Config::default()
    };

    let mut app = TuiApp::new(
        DeviceId::from_bytes([0x55; 32]),
        cfg,
        logs,
        vec!["docs: a.sync-conflict-20261230-050000-ABCDEFG.txt".to_owned()],
    );

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();

    // Folders tab
    terminal.draw(|f| render(f, &app)).unwrap();
    let text = format!("{:?}", terminal.backend().buffer());
    assert!(text.contains("Documents"));

    // Devices tab
    app.handle_key(KeyCode::Tab);
    assert_eq!(app.active_tab, TuiTab::Devices);
    terminal.draw(|f| render(f, &app)).unwrap();

    // Logs tab + filter toggle
    app.handle_key(KeyCode::Tab);
    assert_eq!(app.active_tab, TuiTab::Logs);
    terminal.draw(|f| render(f, &app)).unwrap();
    let log_text = format!("{:?}", terminal.backend().buffer());
    assert!(log_text.contains("peer connected"));
    app.handle_key(KeyCode::Char('f'));
    assert_eq!(app.log_level, LevelFilter::Debug);

    // Conflicts tab
    app.handle_key(KeyCode::Tab);
    assert_eq!(app.active_tab, TuiTab::Conflicts);
    terminal.draw(|f| render(f, &app)).unwrap();
    let conf_text = format!("{:?}", terminal.backend().buffer());
    assert!(conf_text.contains("sync-conflict"));

    app.handle_key(KeyCode::Char('q'));
    assert!(app.should_quit);
}
