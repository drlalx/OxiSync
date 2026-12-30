//! Integration tests for `oxisync-api` (Interop-Gate 3 `G4`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::time::Duration;

use oxisync_api::{ApiState, build_router};
use oxisync_config::{Config, FolderConfig, GuiConfig};
use oxisync_identity::DeviceId;
use oxisync_log::{Level, LiveLogBuffer, LogEntry};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn http_get(addr: std::net::SocketAddr, path: &str, api_key: Option<&str>) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let key_hdr = api_key
        .map(|k| format!("X-API-Key: {k}\r\n"))
        .unwrap_or_default();
    let req =
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{key_hdr}Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    String::from_utf8(resp).unwrap()
}

#[tokio::test]
async fn interop_gate_3_rest_api_auth_events_logs_and_ui() {
    let my_id = DeviceId::from_bytes([0x33; 32]);
    let logs = LiveLogBuffer::new(16);
    logs.push(LogEntry {
        timestamp_ms: 42,
        level: Level::Info,
        target: "oxisync_engine".to_owned(),
        context: None,
        message: "engine ready".to_owned(),
    });
    let cfg = Config {
        folders: vec![FolderConfig {
            id: "docs".to_owned(),
            label: "Docs".to_owned(),
            path: "/tmp/nonexistent-docs".to_owned(),
            ..FolderConfig::default()
        }],
        gui: GuiConfig {
            apikey: "secret-key-42".to_owned(),
            ..GuiConfig::default()
        },
        ..Config::default()
    };

    let state = ApiState::new(my_id, cfg, logs);
    let bus = state.events.clone();
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Web UI served without API key.
    let index = http_get(addr, "/", None).await;
    assert!(index.starts_with("HTTP/1.1 200"));
    assert!(index.contains("OxiSync"));

    // REST requires API key.
    let unauth = http_get(addr, "/rest/system/ping", None).await;
    assert!(unauth.starts_with("HTTP/1.1 403"));

    // Ping succeeds with API key.
    let ping = http_get(addr, "/rest/system/ping", Some("secret-key-42")).await;
    assert!(ping.starts_with("HTTP/1.1 200"));
    assert!(ping.contains("\"pong\""));

    // System status returns canonical Device ID.
    let status = http_get(addr, "/rest/system/status", Some("secret-key-42")).await;
    assert!(status.contains(&my_id.to_canonical_string()));

    // System log exposes live ring buffer.
    let log_resp = http_get(addr, "/rest/system/log", Some("secret-key-42")).await;
    assert!(log_resp.contains("engine ready"));

    // Device ID normalization endpoint.
    let raw_id = my_id.to_canonical_string();
    let dev_resp = http_get(
        addr,
        &format!(
            "/rest/svc/deviceid?id={}",
            raw_id.to_ascii_lowercase().replace('-', "")
        ),
        Some("secret-key-42"),
    )
    .await;
    assert!(dev_resp.contains(&raw_id));

    // Event long-polling wakes up immediately when event is published.
    let poll = tokio::spawn(async move {
        http_get(
            addr,
            "/rest/events?since=0&timeout=5",
            Some("secret-key-42"),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    bus.publish("StateChanged", json!({ "folder": "docs", "to": "idle" }));
    let ev_resp = poll.await.unwrap();
    assert!(ev_resp.starts_with("HTTP/1.1 200"));
    assert!(ev_resp.contains("StateChanged"));

    server.abort();
}
