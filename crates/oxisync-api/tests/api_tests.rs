//! Integration tests for `oxisync-api` (Interop-Gate 3 `G4` + full REST surface).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::{Arc, RwLock};
use std::time::Duration;

use oxisync_api::{ApiState, ConnectionStatus, FolderRuntimeStatus, RuntimeSnapshot, build_router};
use oxisync_config::{Config, FolderConfig, GuiConfig};
use oxisync_identity::DeviceId;
use oxisync_log::{Level, LiveLogBuffer, LogEntry};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

async fn http_req(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    api_key: Option<&str>,
    body: Option<&str>,
) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let key_hdr = api_key
        .map(|k| format!("X-API-Key: {k}\r\n"))
        .unwrap_or_default();
    let payload = body.unwrap_or("");
    let body_hdrs = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{key_hdr}{body_hdrs}Connection: close\r\n\r\n{payload}"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    String::from_utf8(resp).unwrap()
}

async fn http_get(addr: std::net::SocketAddr, path: &str, api_key: Option<&str>) -> String {
    http_req(addr, "GET", path, api_key, None).await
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

    // Unauthenticated health probe and Web UI.
    let health = http_get(addr, "/rest/noauth/health", None).await;
    assert!(health.starts_with("HTTP/1.1 200"));
    assert!(health.contains("\"OK\""));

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

#[tokio::test]
async fn config_persistence_crud_runtime_pause_scan_ignores_and_static_assets() {
    let base = std::env::temp_dir().join(format!("oxisync-api-full-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let assets_dir = base.join("gui");
    let folder_dir = base.join("sync-folder");
    let cfg_path = base.join("config.xml");
    std::fs::create_dir_all(&assets_dir).unwrap();
    std::fs::create_dir_all(&folder_dir).unwrap();
    std::fs::write(assets_dir.join("index.html"), "<h1>custom gui</h1>").unwrap();
    std::fs::write(assets_dir.join("app.js"), "console.log('ok');").unwrap();

    let my_id = DeviceId::from_bytes([0x11; 32]);
    let peer_id = DeviceId::from_bytes([0x22; 32]);
    let runtime = Arc::new(RwLock::new(RuntimeSnapshot::default()));
    {
        let mut rt = runtime.write().unwrap();
        rt.connections.insert(
            peer_id.to_canonical_string(),
            ConnectionStatus {
                address: "127.0.0.1:22000".to_owned(),
                connected: true,
                in_bytes_total: 1024,
                out_bytes_total: 512,
                ..ConnectionStatus::default()
            },
        );
        rt.folders.insert(
            "docs".to_owned(),
            FolderRuntimeStatus {
                state: "idle".to_owned(),
                local_files: 3,
                local_bytes: 900,
                global_files: 4,
                global_bytes: 1200,
                need_files: 1,
                need_bytes: 300,
                in_sync_files: 3,
                in_sync_bytes: 900,
                ..FolderRuntimeStatus::default()
            },
        );
    }

    let (scan_tx, mut scan_rx) = mpsc::unbounded_channel::<String>();
    let state = ApiState::new(my_id, Config::default(), LiveLogBuffer::new(16))
        .with_config_path(cfg_path.clone())
        .with_gui_assets(assets_dir)
        .with_runtime(Arc::clone(&runtime))
        .with_scan_trigger(scan_tx);
    let app = build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Static assets & path traversal protection.
    let js = http_get(addr, "/app.js", None).await;
    assert!(js.starts_with("HTTP/1.1 200"));
    assert!(js.contains("application/javascript"));
    assert!(js.contains("console.log('ok');"));
    let traversal = http_get(addr, "/../config.xml", None).await;
    assert!(traversal.starts_with("HTTP/1.1 404"));

    // Live runtime reflection in connections & db/status & db/completion.
    let conns = http_get(addr, "/rest/system/connections", None).await;
    assert!(conns.contains("127.0.0.1:22000"));
    assert!(conns.contains("\"inBytesTotal\":1024"));
    let db = http_get(addr, "/rest/db/status?folder=docs", None).await;
    assert!(db.contains("\"localFiles\":3"));
    let comp = http_get(addr, "/rest/db/completion?folder=docs", None).await;
    assert!(comp.contains("75"));

    // Folder CRUD persists config.xml.
    let folder_body = json!({
        "id": "docs",
        "label": "Docs",
        "path": folder_dir.display().to_string(),
        "type": "sendreceive"
    })
    .to_string();
    let put_f = http_req(
        addr,
        "PUT",
        "/rest/config/folders/docs",
        None,
        Some(&folder_body),
    )
    .await;
    assert!(put_f.starts_with("HTTP/1.1 200"));
    assert!(cfg_path.exists());
    let saved_xml = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved_xml.contains("id=\"docs\""));

    // Scan trigger reaches receiver.
    let scan_resp = http_req(addr, "POST", "/rest/db/scan?folder=docs", None, None).await;
    assert!(scan_resp.starts_with("HTTP/1.1 200"));
    let mut got_docs = false;
    while let Ok(item) = scan_rx.try_recv() {
        if item == "docs" {
            got_docs = true;
        }
    }
    assert!(got_docs);

    // Ignores write & read roundtrip.
    let ign_body = json!({ "ignore": ["*.tmp", "cache/"] }).to_string();
    let post_ign = http_req(
        addr,
        "POST",
        "/rest/db/ignores?folder=docs",
        None,
        Some(&ign_body),
    )
    .await;
    assert!(post_ign.starts_with("HTTP/1.1 200"));
    let get_ign = http_get(addr, "/rest/db/ignores?folder=docs", None).await;
    assert!(get_ign.contains("*.tmp"));

    // Global pause / resume toggle.
    let pause = http_req(addr, "POST", "/rest/system/pause", None, None).await;
    assert!(pause.starts_with("HTTP/1.1 200"));
    assert!(runtime.read().unwrap().paused_global);
    let resume = http_req(addr, "POST", "/rest/system/resume", None, None).await;
    assert!(resume.starts_with("HTTP/1.1 200"));
    assert!(!runtime.read().unwrap().paused_global);

    // Device CRUD add + delete.
    let dev_body = json!({
        "deviceID": peer_id.to_canonical_string(),
        "name": "Peer",
        "addresses": ["tcp://127.0.0.1:22001"]
    })
    .to_string();
    let put_d = http_req(
        addr,
        "PUT",
        &format!("/rest/config/devices/{}", peer_id.to_canonical_string()),
        None,
        Some(&dev_body),
    )
    .await;
    assert!(put_d.starts_with("HTTP/1.1 200"));
    let del_d = http_req(
        addr,
        "DELETE",
        &format!("/rest/config/devices/{}", peer_id.to_canonical_string()),
        None,
        None,
    )
    .await;
    assert!(del_d.starts_with("HTTP/1.1 200"));

    // Config endpoints required by Syncthing UI.
    assert!(
        http_get(addr, "/rest/config/insync", None)
            .await
            .contains("true")
    );
    assert!(http_get(addr, "/rest/svc/lang", None).await.contains("en"));
    assert!(
        http_get(addr, "/rest/svc/random/string?length=16", None)
            .await
            .contains("random")
    );
    assert!(
        http_get(addr, "/rest/system/error", None)
            .await
            .contains("errors")
    );
    assert!(
        http_get(addr, "/rest/system/discovery", None)
            .await
            .starts_with("HTTP/1.1 200")
    );

    server.abort();
    let _ = std::fs::remove_dir_all(&base);
}
