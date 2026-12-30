//! Syncthing-compatible REST API (`/rest/...`), long-polling event stream
//! (`/rest/events`), live runtime snapshots, config persistence, and embedded /
//! static Web UI server (port 8384).

#![forbid(unsafe_code)]

pub mod events;
mod web_ui;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post, put};
use axum::{Router, middleware};
use oxisync_config::{
    Compression, Config, DeviceConfig, FolderConfig, FolderDeviceConfig, FolderType,
};
use oxisync_fs::{ConflictResolution, find_conflicts, resolve_conflict, safe_join};
use oxisync_identity::DeviceId;
use oxisync_log::{LiveLogBuffer, now_unix_ms};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

pub use events::{EventBus, SyncthingEvent};
pub use web_ui::EMBEDDED_INDEX_HTML;

/// Live connection snapshot for a single peer device.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ConnectionStatus {
    /// Remote socket or multiaddr string.
    pub address: String,
    /// Last activity timestamp (RFC 3339 or Unix string).
    pub at: String,
    /// Peer client version reported in BEP `Hello`.
    #[serde(rename = "clientVersion")]
    pub client_version: String,
    /// Whether the peer is currently connected.
    pub connected: bool,
    /// Negotiated TLS cipher/protocol description.
    pub crypto: String,
    /// Total bytes received from this peer.
    #[serde(rename = "inBytesTotal")]
    pub in_bytes_total: u64,
    /// Total bytes sent to this peer.
    #[serde(rename = "outBytesTotal")]
    pub out_bytes_total: u64,
    /// Whether the peer is paused.
    pub paused: bool,
    /// Session start timestamp.
    #[serde(rename = "startedAt")]
    pub started_at: String,
    /// Transport type (`tcp-client`, `tcp-server`, etc.).
    #[serde(rename = "type")]
    pub r#type: String,
}

/// Live runtime status snapshot for a single synchronized folder.
#[derive(Debug, Clone, Serialize)]
pub struct FolderRuntimeStatus {
    /// Current state (`idle`, `scanning`, `syncing`, `paused`, `error`).
    pub state: String,
    /// Number of known global files.
    #[serde(rename = "globalFiles")]
    pub global_files: u64,
    /// Sum of global file sizes in bytes.
    #[serde(rename = "globalBytes")]
    pub global_bytes: u64,
    /// Number of local files.
    #[serde(rename = "localFiles")]
    pub local_files: u64,
    /// Sum of local file sizes in bytes.
    #[serde(rename = "localBytes")]
    pub local_bytes: u64,
    /// Files still needed locally.
    #[serde(rename = "needFiles")]
    pub need_files: u64,
    /// Bytes still needed locally.
    #[serde(rename = "needBytes")]
    pub need_bytes: u64,
    /// Files currently in sync.
    #[serde(rename = "inSyncFiles")]
    pub in_sync_files: u64,
    /// Bytes currently in sync.
    #[serde(rename = "inSyncBytes")]
    pub in_sync_bytes: u64,
    /// Number of folder errors.
    pub errors: u64,
    /// Timestamp of the last completed scan.
    #[serde(rename = "lastScan")]
    pub last_scan: String,
}

impl Default for FolderRuntimeStatus {
    fn default() -> Self {
        Self {
            state: "idle".to_owned(),
            global_files: 0,
            global_bytes: 0,
            local_files: 0,
            local_bytes: 0,
            need_files: 0,
            need_bytes: 0,
            in_sync_files: 0,
            in_sync_bytes: 0,
            errors: 0,
            last_scan: String::new(),
        }
    }
}

/// Mutable runtime telemetry shared between the sync daemon and the REST API.
#[derive(Debug, Clone, Default)]
pub struct RuntimeSnapshot {
    /// Global pause switch (used by Android RunConditions and Web UI Pause button).
    pub paused_global: bool,
    /// Active peer connection snapshots keyed by canonical Device ID.
    pub connections: HashMap<String, ConnectionStatus>,
    /// Folder status snapshots keyed by folder ID.
    pub folders: HashMap<String, FolderRuntimeStatus>,
    /// Discovered LAN/global peer addresses keyed by canonical Device ID.
    pub discovered_peers: HashMap<String, Vec<String>>,
    /// Recent system-level error messages shown in `/rest/system/error`.
    pub system_errors: Vec<String>,
}

/// Shared state injected into all REST and Web-UI handlers.
#[derive(Clone)]
pub struct ApiState {
    /// Local device identity.
    pub my_id: DeviceId,
    /// Process start instant for `uptime` reporting.
    pub started_at: Instant,
    /// Live Syncthing-compatible configuration.
    pub config: Arc<RwLock<Config>>,
    /// Optional path to `config.xml` for atomic persistence on mutations.
    pub config_path: Option<PathBuf>,
    /// Live log ring buffer backing `/rest/system/log`.
    pub live_logs: LiveLogBuffer,
    /// Event bus backing `/rest/events`.
    pub events: EventBus,
    /// Optional path to an external Syncthing `gui/default/` asset directory.
    pub gui_assets_dir: Option<PathBuf>,
    /// Live runtime telemetry shared with the background sync daemon.
    pub runtime: Arc<RwLock<RuntimeSnapshot>>,
    /// Optional trigger channel notifying the daemon scanner/syncer to run.
    pub scan_tx: Option<UnboundedSender<String>>,
}

impl ApiState {
    /// Constructs a new [`ApiState`] with default empty event bus and runtime snapshot.
    #[must_use]
    pub fn new(my_id: DeviceId, config: Config, live_logs: LiveLogBuffer) -> Self {
        Self {
            my_id,
            started_at: Instant::now(),
            config: Arc::new(RwLock::new(config)),
            config_path: None,
            live_logs,
            events: EventBus::new(1024),
            gui_assets_dir: None,
            runtime: Arc::new(RwLock::new(RuntimeSnapshot::default())),
            scan_tx: None,
        }
    }

    /// Sets an external `gui/default/` directory to serve instead of the embedded Web UI.
    #[must_use]
    pub fn with_gui_assets(mut self, dir: PathBuf) -> Self {
        self.gui_assets_dir = Some(dir);
        self
    }

    /// Enables atomic `config.xml` persistence when REST config endpoints mutate state.
    #[must_use]
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// Injects a shared live [`RuntimeSnapshot`] updated by the background daemon.
    #[must_use]
    pub fn with_runtime(mut self, runtime: Arc<RwLock<RuntimeSnapshot>>) -> Self {
        self.runtime = runtime;
        self
    }

    /// Attaches a scan trigger channel used by `POST /rest/db/scan` and config updates.
    #[must_use]
    pub fn with_scan_trigger(mut self, tx: UnboundedSender<String>) -> Self {
        self.scan_tx = Some(tx);
        self
    }

    fn current_apikey(&self) -> String {
        self.config
            .read()
            .map(|c| c.gui.apikey.clone())
            .unwrap_or_default()
    }
}

/// Builds the Axum [`Router`] exposing Syncthing-compatible `/rest/...` routes
/// and the Web UI / static assets on `/`.
pub fn build_router(state: ApiState) -> Router {
    let rest = Router::new()
        .route("/system/ping", get(ping).post(ping))
        .route("/system/status", get(system_status))
        .route("/system/version", get(system_version))
        .route("/system/log", get(system_log))
        .route("/system/connections", get(system_connections))
        .route("/system/pause", post(system_pause))
        .route("/system/resume", post(system_resume))
        .route("/system/error", get(system_error))
        .route("/system/error/clear", post(system_error_clear))
        .route("/system/discovery", get(system_discovery))
        .route("/system/paths", get(system_paths))
        .route("/system/upgrade", get(system_upgrade))
        .route("/config", get(get_config).put(put_config))
        .route("/config/insync", get(config_insync))
        .route("/config/folders", get(get_folders))
        .route(
            "/config/folders/{id}",
            put(put_folder).delete(delete_folder),
        )
        .route("/config/devices", get(get_devices))
        .route(
            "/config/devices/{id}",
            put(put_device).delete(delete_device),
        )
        .route("/config/defaults/folder", get(default_folder))
        .route("/config/defaults/device", get(default_device))
        .route("/config/defaults/ignores", get(default_ignores))
        .route("/config/gui", get(get_gui))
        .route("/config/options", get(get_options))
        .route("/db/status", get(db_status))
        .route("/db/scan", post(db_scan))
        .route("/db/completion", get(db_completion))
        .route("/db/ignores", get(get_db_ignores).post(post_db_ignores))
        .route("/stats/folder", get(stats_folder))
        .route("/stats/device", get(stats_device))
        .route("/svc/deviceid", get(svc_deviceid))
        .route("/svc/lang", get(svc_lang))
        .route("/svc/random/string", get(svc_random_string))
        .route("/cluster/pending/devices", get(empty_object))
        .route("/cluster/pending/folders", get(empty_object))
        .route("/events", get(get_events))
        .route("/oxisync/conflicts", get(list_conflicts))
        .route("/oxisync/conflicts/resolve", post(resolve_conflict_api))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));

    Router::new()
        .route("/", get(serve_index))
        .route("/rest/noauth/health", get(noauth_health))
        .nest("/rest", rest)
        .fallback(get(serve_static_asset))
        .with_state(state)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn require_api_key(
    State(state): State<ApiState>,
    headers: HeaderMap,
    req: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    let expected = state.current_apikey();
    if expected.is_empty() {
        return next.run(req).await;
    }
    let supplied = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
        })
        .unwrap_or("");

    if ct_eq(supplied.as_bytes(), expected.as_bytes()) {
        next.run(req).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "CSRF or API key check failed" })),
        )
            .into_response()
    }
}

fn save_config_if_configured(state: &ApiState) -> Result<(), String> {
    let Some(path) = &state.config_path else {
        return Ok(());
    };
    let xml = state
        .config
        .read()
        .map_err(|_| "config lock poisoned".to_owned())?
        .to_xml()
        .map_err(|e| e.to_string())?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.xml");
    let tmp = parent.join(format!(".{file_name}.tmp"));
    std::fs::write(&tmp, xml.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn noauth_health() -> Json<Value> {
    Json(json!({ "status": "OK" }))
}

async fn serve_index(State(state): State<ApiState>) -> Response {
    if let Some(dir) = &state.gui_assets_dir {
        let index = dir.join("index.html");
        if let Ok(content) = std::fs::read_to_string(index) {
            return Html(content).into_response();
        }
    }
    Html(EMBEDDED_INDEX_HTML.to_owned()).into_response()
}

async fn serve_static_asset(State(state): State<ApiState>, uri: Uri) -> Response {
    let Some(dir) = &state.gui_assets_dir else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let rel = uri.path().trim_start_matches('/');
    if rel.is_empty() || rel.starts_with("rest/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let Ok(full) = safe_join(dir, rel) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !full.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match std::fs::read(&full) {
        Ok(bytes) => {
            let ct = mime_type_for_path(&full);
            (StatusCode::OK, [(header::CONTENT_TYPE, ct)], bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn ping() -> Json<Value> {
    Json(json!({ "ping": "pong" }))
}

async fn empty_object() -> Json<Value> {
    Json(json!({}))
}

async fn system_status(State(state): State<ApiState>) -> Json<Value> {
    let paused = state.runtime.read().is_ok_and(|r| r.paused_global);
    let my_addr = state
        .config
        .read()
        .ok()
        .map(|c| c.gui.address.clone())
        .unwrap_or_default();
    Json(json!({
        "myID": state.my_id.to_canonical_string(),
        "uptime": state.started_at.elapsed().as_secs(),
        "alloc": 0,
        "sys": 0,
        "goroutines": 0,
        "tilde": std::env::var("HOME").unwrap_or_default(),
        "guiAddressUsed": my_addr,
        "paused": paused,
    }))
}

async fn system_version() -> Json<Value> {
    Json(json!({
        "version": format!("v{}", env!("CARGO_PKG_VERSION")),
        "longVersion": format!("oxisync v{} (Rust MPL-2.0, Syncthing-compatible)", env!("CARGO_PKG_VERSION")),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "isBeta": false,
        "isCandidate": false,
        "isRelease": true,
    }))
}

async fn system_log(State(state): State<ApiState>) -> Json<Value> {
    let entries: Vec<Value> = state
        .live_logs
        .snapshot()
        .into_iter()
        .map(|e| {
            json!({
                "when": e.timestamp_ms,
                "level": format!("{:?}", e.level),
                "target": e.target,
                "context": e.context,
                "message": e.message,
            })
        })
        .collect();
    Json(json!({ "messages": entries }))
}

async fn system_connections(State(state): State<ApiState>) -> Json<Value> {
    let (conns, paused) = state
        .runtime
        .read()
        .map(|r| (r.connections.clone(), r.paused_global))
        .unwrap_or_default();
    let mut in_total = 0u64;
    let mut out_total = 0u64;
    for c in conns.values() {
        in_total = in_total.saturating_add(c.in_bytes_total);
        out_total = out_total.saturating_add(c.out_bytes_total);
    }
    Json(json!({
        "connections": conns,
        "total": {
            "inBytesTotal": in_total,
            "outBytesTotal": out_total,
            "paused": paused,
        }
    }))
}

async fn system_pause(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    set_paused_state(&state, params.get("device").map(String::as_str), true)
}

async fn system_resume(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    set_paused_state(&state, params.get("device").map(String::as_str), false)
}

fn set_paused_state(state: &ApiState, device_param: Option<&str>, paused: bool) -> Response {
    let ev_name = if paused {
        "DevicePaused"
    } else {
        "DeviceResumed"
    };
    if let Some(dev_raw) = device_param {
        let Ok(target_id) = DeviceId::parse(dev_raw) else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid device ID" })),
            )
                .into_response();
        };
        if let Ok(mut cfg) = state.config.write() {
            for dev in &mut cfg.devices {
                if dev.id == target_id {
                    dev.paused = paused;
                }
            }
        }
        let _ = save_config_if_configured(state);
        state.events.publish(
            ev_name,
            json!({ "device": target_id.to_canonical_string() }),
        );
        return (
            StatusCode::OK,
            Json(json!({ "status": "ok", "paused": paused })),
        )
            .into_response();
    }

    if let Ok(mut rt) = state.runtime.write() {
        rt.paused_global = paused;
    }
    state.events.publish(ev_name, json!({ "device": "global" }));
    (
        StatusCode::OK,
        Json(json!({ "status": "ok", "paused": paused })),
    )
        .into_response()
}

async fn system_error(State(state): State<ApiState>) -> Json<Value> {
    let errors: Vec<Value> = state
        .runtime
        .read()
        .map(|r| {
            r.system_errors
                .iter()
                .map(|m| json!({ "when": now_unix_ms(), "message": m }))
                .collect()
        })
        .unwrap_or_default();
    Json(json!({ "errors": errors }))
}

async fn system_error_clear(State(state): State<ApiState>) -> Json<Value> {
    if let Ok(mut rt) = state.runtime.write() {
        rt.system_errors.clear();
    }
    Json(json!({ "status": "ok" }))
}

async fn system_discovery(State(state): State<ApiState>) -> Json<Value> {
    let map: HashMap<String, Value> = state
        .runtime
        .read()
        .map(|r| {
            r.discovered_peers
                .iter()
                .map(|(id, addrs)| (id.clone(), json!({ "addresses": addrs })))
                .collect()
        })
        .unwrap_or_default();
    Json(json!(map))
}

async fn system_paths(State(state): State<ApiState>) -> Json<Value> {
    let cfg_path = state
        .config_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let home_dir = state
        .config_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Json(json!({
        "config": cfg_path,
        "dataDir": home_dir,
        "baseDir": home_dir,
    }))
}

async fn system_upgrade() -> Json<Value> {
    let ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    Json(json!({
        "latest": ver,
        "majorNewer": false,
        "newer": false,
        "running": ver,
    }))
}

fn config_to_json(cfg: &Config) -> Value {
    let folders: Vec<Value> = cfg
        .folders
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "label": f.label,
                "path": f.path,
                "type": format!("{:?}", f.folder_type).to_ascii_lowercase(),
                "rescanIntervalS": f.rescan_interval_s,
                "fsWatcherEnabled": f.fs_watcher_enabled,
                "fsWatcherDelayS": f.fs_watcher_delay_s,
                "paused": f.paused,
                "markerName": f.marker_name,
                "devices": f.devices.iter().map(|d| json!({
                    "deviceID": d.id.to_canonical_string(),
                    "introducedBy": d.introduced_by,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let devices: Vec<Value> = cfg
        .devices
        .iter()
        .map(|d| {
            json!({
                "deviceID": d.id.to_canonical_string(),
                "name": d.name,
                "addresses": d.addresses,
                "compression": format!("{:?}", d.compression).to_ascii_lowercase(),
                "introducer": d.introducer,
                "paused": d.paused,
                "untrusted": d.untrusted,
            })
        })
        .collect();
    json!({
        "version": cfg.version,
        "folders": folders,
        "devices": devices,
        "gui": {
            "enabled": cfg.gui.enabled,
            "address": cfg.gui.address,
            "useTLS": cfg.gui.tls,
            "theme": cfg.gui.theme,
            "user": cfg.gui.user,
        },
        "options": {
            "listenAddresses": cfg.options.listen_addresses,
            "globalAnnounceEnabled": cfg.options.global_announce_enabled,
            "localAnnounceEnabled": cfg.options.local_announce_enabled,
            "localAnnouncePort": cfg.options.local_announce_port,
            "relaysEnabled": cfg.options.relays_enabled,
            "natEnabled": cfg.options.nat_enabled,
            "maxSendKbps": cfg.options.max_send_kbps,
            "maxRecvKbps": cfg.options.max_recv_kbps,
            "reconnectionIntervalS": cfg.options.reconnection_interval_s,
        }
    })
}

fn parse_folder_type(raw: &str) -> FolderType {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sendonly" => FolderType::SendOnly,
        "receiveonly" => FolderType::ReceiveOnly,
        "receiveencrypted" => FolderType::ReceiveEncrypted,
        _ => FolderType::SendReceive,
    }
}

fn parse_compression(raw: &str) -> Compression {
    match raw.trim().to_ascii_lowercase().as_str() {
        "never" => Compression::Never,
        "always" => Compression::Always,
        _ => Compression::Metadata,
    }
}

fn folder_from_json(id_override: Option<&str>, v: &Value) -> Result<FolderConfig, String> {
    let id = id_override
        .or_else(|| v.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing folder id".to_owned())?
        .to_owned();
    let path = v
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing folder path".to_owned())?
        .to_owned();
    let label = v
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_owned();
    let folder_type = v
        .get("type")
        .and_then(Value::as_str)
        .map(parse_folder_type)
        .unwrap_or_default();
    let rescan_interval_s = v
        .get("rescanIntervalS")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(3600);
    let fs_watcher_enabled = v
        .get("fsWatcherEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let paused = v.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let marker_name = v
        .get("markerName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(".stfolder")
        .to_owned();
    let mut devices = Vec::new();
    if let Some(arr) = v.get("devices").and_then(Value::as_array) {
        for item in arr {
            if let Some(raw_id) = item.get("deviceID").and_then(Value::as_str) {
                let parsed = DeviceId::parse(raw_id).map_err(|e| e.to_string())?;
                devices.push(FolderDeviceConfig {
                    id: parsed,
                    encryption_password: item
                        .get("encryptionPassword")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    introduced_by: item
                        .get("introducedBy")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                });
            }
        }
    }
    Ok(FolderConfig {
        id,
        label,
        path,
        folder_type,
        rescan_interval_s,
        fs_watcher_enabled,
        paused,
        marker_name,
        devices,
        ..FolderConfig::default()
    })
}

fn device_from_json(id_override: Option<&str>, v: &Value) -> Result<DeviceConfig, String> {
    let raw_id = id_override
        .or_else(|| v.get("deviceID").and_then(Value::as_str))
        .ok_or_else(|| "missing deviceID".to_owned())?;
    let id = DeviceId::parse(raw_id).map_err(|e| e.to_string())?;
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let addresses = v
        .get("addresses")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| vec!["dynamic".to_owned()]);
    let compression = v
        .get("compression")
        .and_then(Value::as_str)
        .map(parse_compression)
        .unwrap_or_default();
    Ok(DeviceConfig {
        id,
        name,
        addresses,
        compression,
        introducer: v
            .get("introducer")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        paused: v.get("paused").and_then(Value::as_bool).unwrap_or(false),
        untrusted: v.get("untrusted").and_then(Value::as_bool).unwrap_or(false),
        auto_accept_folders: v
            .get("autoAcceptFolders")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        max_send_kbps: 0,
        max_recv_kbps: 0,
        num_connections: 0,
    })
}

async fn get_config(State(state): State<ApiState>) -> Json<Value> {
    let json = state
        .config
        .read()
        .map(|cfg| config_to_json(&cfg))
        .unwrap_or_else(|_| json!({}));
    Json(json)
}

async fn config_insync() -> Json<Value> {
    Json(json!({ "configInSync": true }))
}

async fn put_config(State(state): State<ApiState>, Json(body): Json<Value>) -> Response {
    let parsed_folders = match body.get("folders").and_then(Value::as_array) {
        Some(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                match folder_from_json(None, item) {
                    Ok(f) => out.push(f),
                    Err(err) => {
                        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })))
                            .into_response();
                    }
                }
            }
            Some(out)
        }
        None => None,
    };
    let parsed_devices = match body.get("devices").and_then(Value::as_array) {
        Some(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                match device_from_json(None, item) {
                    Ok(d) => out.push(d),
                    Err(err) => {
                        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })))
                            .into_response();
                    }
                }
            }
            Some(out)
        }
        None => None,
    };

    if let Ok(mut cfg) = state.config.write() {
        if let Some(folders) = parsed_folders {
            cfg.folders = folders;
        }
        if let Some(devices) = parsed_devices {
            cfg.devices = devices;
        }
        if let Some(theme) = body
            .get("gui")
            .and_then(|g| g.get("theme"))
            .and_then(Value::as_str)
        {
            cfg.gui.theme = theme.to_owned();
        }
        if let Some(opts) = body.get("options") {
            if let Some(v) = opts.get("localAnnounceEnabled").and_then(Value::as_bool) {
                cfg.options.local_announce_enabled = v;
            }
            if let Some(v) = opts.get("globalAnnounceEnabled").and_then(Value::as_bool) {
                cfg.options.global_announce_enabled = v;
            }
            if let Some(v) = opts.get("relaysEnabled").and_then(Value::as_bool) {
                cfg.options.relays_enabled = v;
            }
            if let Some(v) = opts.get("natEnabled").and_then(Value::as_bool) {
                cfg.options.nat_enabled = v;
            }
            if let Some(v) = opts
                .get("maxSendKbps")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
            {
                cfg.options.max_send_kbps = v;
            }
            if let Some(v) = opts
                .get("maxRecvKbps")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
            {
                cfg.options.max_recv_kbps = v;
            }
        }
    }
    if let Err(err) = save_config_if_configured(&state) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response();
    }
    if let Some(tx) = &state.scan_tx {
        let _ = tx.send(String::new());
    }
    state.events.publish("ConfigSaved", json!({}));
    (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response()
}

async fn get_folders(State(state): State<ApiState>) -> Json<Value> {
    let v = state
        .config
        .read()
        .ok()
        .and_then(|c| config_to_json(&c).get("folders").cloned())
        .unwrap_or_else(|| json!([]));
    Json(v)
}

async fn put_folder(
    State(state): State<ApiState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let folder = match folder_from_json(Some(&id), &body) {
        Ok(f) => f,
        Err(err) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
        }
    };
    if let Ok(mut cfg) = state.config.write() {
        if let Some(existing) = cfg.folders.iter_mut().find(|f| f.id == folder.id) {
            *existing = folder;
        } else {
            cfg.folders.push(folder);
        }
    }
    if let Err(err) = save_config_if_configured(&state) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response();
    }
    if let Some(tx) = &state.scan_tx {
        let _ = tx.send(id);
    }
    state.events.publish("ConfigSaved", json!({}));
    (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response()
}

async fn delete_folder(State(state): State<ApiState>, AxumPath(id): AxumPath<String>) -> Response {
    let mut removed = false;
    if let Ok(mut cfg) = state.config.write() {
        let before = cfg.folders.len();
        cfg.folders.retain(|f| f.id != id);
        removed = cfg.folders.len() < before;
    }
    if !removed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "folder not found" })),
        )
            .into_response();
    }
    if let Err(err) = save_config_if_configured(&state) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response();
    }
    state.events.publish("ConfigSaved", json!({}));
    (StatusCode::OK, Json(json!({ "status": "deleted" }))).into_response()
}

async fn get_devices(State(state): State<ApiState>) -> Json<Value> {
    let v = state
        .config
        .read()
        .ok()
        .and_then(|c| config_to_json(&c).get("devices").cloned())
        .unwrap_or_else(|| json!([]));
    Json(v)
}

async fn put_device(
    State(state): State<ApiState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let device = match device_from_json(Some(&id), &body) {
        Ok(d) => d,
        Err(err) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
        }
    };
    if let Ok(mut cfg) = state.config.write() {
        if let Some(existing) = cfg.devices.iter_mut().find(|d| d.id == device.id) {
            *existing = device;
        } else {
            cfg.devices.push(device);
        }
    }
    if let Err(err) = save_config_if_configured(&state) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response();
    }
    if let Some(tx) = &state.scan_tx {
        let _ = tx.send(String::new());
    }
    state.events.publish("ConfigSaved", json!({}));
    (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response()
}

async fn delete_device(State(state): State<ApiState>, AxumPath(id): AxumPath<String>) -> Response {
    let Ok(target_id) = DeviceId::parse(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid device ID" })),
        )
            .into_response();
    };
    let mut removed = false;
    if let Ok(mut cfg) = state.config.write() {
        let before = cfg.devices.len();
        cfg.devices.retain(|d| d.id != target_id);
        removed = cfg.devices.len() < before;
    }
    if !removed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "device not found" })),
        )
            .into_response();
    }
    if let Err(err) = save_config_if_configured(&state) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response();
    }
    state.events.publish("ConfigSaved", json!({}));
    (StatusCode::OK, Json(json!({ "status": "deleted" }))).into_response()
}

async fn default_folder() -> Json<Value> {
    Json(json!({
        "id": "",
        "label": "",
        "path": "",
        "type": "sendreceive",
        "rescanIntervalS": 3600,
        "fsWatcherEnabled": true,
        "fsWatcherDelayS": 10,
        "paused": false,
        "markerName": ".stfolder",
        "devices": [],
    }))
}

async fn default_device() -> Json<Value> {
    Json(json!({
        "deviceID": "",
        "name": "",
        "addresses": ["dynamic"],
        "compression": "metadata",
        "introducer": false,
        "paused": false,
        "untrusted": false,
    }))
}

async fn default_ignores() -> Json<Value> {
    Json(json!({ "lines": [] }))
}

async fn get_gui(State(state): State<ApiState>) -> Json<Value> {
    let v = state
        .config
        .read()
        .ok()
        .and_then(|c| config_to_json(&c).get("gui").cloned())
        .unwrap_or_else(|| json!({}));
    Json(v)
}

async fn get_options(State(state): State<ApiState>) -> Json<Value> {
    let v = state
        .config
        .read()
        .ok()
        .and_then(|c| config_to_json(&c).get("options").cloned())
        .unwrap_or_else(|| json!({}));
    Json(v)
}

async fn db_status(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let folder = params.get("folder").cloned().unwrap_or_default();
    let st = state
        .runtime
        .read()
        .ok()
        .and_then(|r| r.folders.get(&folder).cloned())
        .unwrap_or_default();
    Json(json!({
        "folder": folder,
        "state": st.state,
        "globalFiles": st.global_files,
        "globalBytes": st.global_bytes,
        "localFiles": st.local_files,
        "localBytes": st.local_bytes,
        "needFiles": st.need_files,
        "needBytes": st.need_bytes,
        "inSyncFiles": st.in_sync_files,
        "inSyncBytes": st.in_sync_bytes,
        "errors": st.errors,
        "lastScan": st.last_scan,
    }))
}

async fn db_scan(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let folder = params.get("folder").cloned().unwrap_or_default();
    if let Some(tx) = &state.scan_tx {
        let _ = tx.send(folder.clone());
    }
    state.events.publish(
        "StateChanged",
        json!({ "folder": folder, "from": "idle", "to": "scanning" }),
    );
    (StatusCode::OK, Json(json!({ "status": "scheduled" }))).into_response()
}

async fn db_completion(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let folder = params.get("folder").cloned().unwrap_or_default();
    let st = state
        .runtime
        .read()
        .ok()
        .and_then(|r| r.folders.get(&folder).cloned())
        .unwrap_or_default();
    let pct = if st.global_bytes == 0 {
        100.0
    } else {
        let done = st.global_bytes.saturating_sub(st.need_bytes);
        #[allow(clippy::cast_precision_loss)]
        {
            (done as f64 / st.global_bytes as f64) * 100.0
        }
    };
    Json(json!({
        "completion": pct,
        "globalBytes": st.global_bytes,
        "needBytes": st.need_bytes,
        "needItems": st.need_files,
    }))
}

async fn get_db_ignores(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let folder_id = params.get("folder").map(String::as_str).unwrap_or("");
    let folder_path = state.config.read().ok().and_then(|c| {
        c.folders
            .iter()
            .find(|f| f.id == folder_id)
            .map(|f| PathBuf::from(&f.path))
    });
    let Some(root) = folder_path else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "folder not found" })),
        )
            .into_response();
    };
    let ignore_path = root.join(".stignore");
    let lines: Vec<String> = std::fs::read_to_string(ignore_path)
        .map(|raw| raw.lines().map(str::to_owned).collect())
        .unwrap_or_default();
    Json(json!({ "ignore": lines, "expanded": lines })).into_response()
}

#[derive(Deserialize)]
struct IgnoreBody {
    ignore: Vec<String>,
}

async fn post_db_ignores(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
    Json(body): Json<IgnoreBody>,
) -> Response {
    let folder_id = params.get("folder").map(String::as_str).unwrap_or("");
    let folder_path = state.config.read().ok().and_then(|c| {
        c.folders
            .iter()
            .find(|f| f.id == folder_id)
            .map(|f| PathBuf::from(&f.path))
    });
    let Some(root) = folder_path else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "folder not found" })),
        )
            .into_response();
    };
    if let Err(err) = std::fs::create_dir_all(&root) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response();
    }
    let mut text = body.ignore.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    let ignore_path = root.join(".stignore");
    if let Err(err) = std::fs::write(ignore_path, text.as_bytes()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response();
    }
    if let Some(tx) = &state.scan_tx {
        let _ = tx.send(folder_id.to_owned());
    }
    Json(json!({ "ignore": body.ignore, "expanded": body.ignore })).into_response()
}

async fn stats_folder(State(state): State<ApiState>) -> Json<Value> {
    let map: HashMap<String, Value> = state
        .runtime
        .read()
        .map(|r| {
            r.folders
                .iter()
                .map(|(id, st)| {
                    (
                        id.clone(),
                        json!({ "lastScan": st.last_scan, "lastFile": {} }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Json(json!(map))
}

async fn stats_device(State(state): State<ApiState>) -> Json<Value> {
    let map: HashMap<String, Value> = state
        .runtime
        .read()
        .map(|r| {
            r.connections
                .iter()
                .map(|(id, c)| {
                    (
                        id.clone(),
                        json!({ "lastSeen": c.at, "lastConnectionDurationS": 0 }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Json(json!(map))
}

async fn svc_deviceid(Query(params): Query<HashMap<String, String>>) -> Json<Value> {
    let raw = params.get("id").map(String::as_str).unwrap_or("");
    match DeviceId::parse(raw) {
        Ok(id) => Json(json!({ "id": id.to_canonical_string() })),
        Err(err) => Json(json!({ "error": err.to_string() })),
    }
}

async fn svc_lang() -> Json<Value> {
    Json(json!(["en", "de"]))
}

async fn svc_random_string(Query(params): Query<HashMap<String, String>>) -> Json<Value> {
    let len = params
        .get("length")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(32)
        .clamp(1, 128);
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut seed = now_unix_ms() ^ (u64::from(std::process::id()) << 17);
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let idx = usize::try_from((seed >> 33) % (ALPHABET.len() as u64)).unwrap_or(0);
        if let Some(&ch) = ALPHABET.get(idx) {
            out.push(char::from(ch));
        }
    }
    Json(json!({ "random": out }))
}

#[derive(Deserialize)]
struct EventsQuery {
    since: Option<u64>,
    limit: Option<usize>,
    timeout: Option<u64>,
}

async fn get_events(
    State(state): State<ApiState>,
    Query(q): Query<EventsQuery>,
) -> Json<Vec<SyncthingEvent>> {
    let since = q.since.unwrap_or(0);
    let limit = q.limit.unwrap_or(100).min(1000);
    let timeout = Duration::from_secs(q.timeout.unwrap_or(0).min(60));
    Json(state.events.wait_since(since, limit, timeout).await)
}

#[derive(Serialize)]
struct ConflictItem {
    folder: String,
    path: String,
}

async fn list_conflicts(State(state): State<ApiState>) -> Json<Value> {
    let folders: Vec<(String, PathBuf)> = state
        .config
        .read()
        .map(|c| {
            c.folders
                .iter()
                .map(|f| (f.id.clone(), PathBuf::from(&f.path)))
                .collect()
        })
        .unwrap_or_default();

    let mut conflicts = Vec::new();
    for (id, root) in folders {
        if let Ok(found) = find_conflicts(&root) {
            for path in found {
                conflicts.push(ConflictItem {
                    folder: id.clone(),
                    path,
                });
            }
        }
    }
    Json(json!({ "conflicts": conflicts }))
}

#[derive(Deserialize)]
struct ResolveConflictBody {
    folder: String,
    path: String,
    resolution: String,
}

async fn resolve_conflict_api(
    State(state): State<ApiState>,
    Json(body): Json<ResolveConflictBody>,
) -> Response {
    let folder_path = state.config.read().ok().and_then(|c| {
        c.folders
            .iter()
            .find(|f| f.id == body.folder)
            .map(|f| PathBuf::from(&f.path))
    });
    let Some(root) = folder_path else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "folder not found" })),
        )
            .into_response();
    };
    let resolution = match body.resolution.as_str() {
        "keep_original" => ConflictResolution::KeepOriginal,
        "keep_conflict" => ConflictResolution::KeepConflict,
        "keep_both" => ConflictResolution::KeepBoth,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid resolution" })),
            )
                .into_response();
        }
    };
    match resolve_conflict(Path::new(&root), &body.path, resolution) {
        Ok(()) => (StatusCode::OK, Json(json!({ "status": "resolved" }))).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}
