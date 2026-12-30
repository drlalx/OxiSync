//! Syncthing-compatible REST API (`/rest/...`), long-polling event stream
//! (`/rest/events`), and embedded Web UI server (port 8384).

#![forbid(unsafe_code)]

pub mod events;
mod web_ui;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use oxisync_config::Config;
use oxisync_fs::{ConflictResolution, find_conflicts, resolve_conflict};
use oxisync_identity::DeviceId;
use oxisync_log::LiveLogBuffer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use events::{EventBus, SyncthingEvent};
pub use web_ui::EMBEDDED_INDEX_HTML;

/// Shared state injected into all REST and Web-UI handlers.
#[derive(Clone)]
pub struct ApiState {
    /// Local device identity.
    pub my_id: DeviceId,
    /// Process start instant for `uptime` reporting.
    pub started_at: Instant,
    /// Live Syncthing-compatible configuration.
    pub config: Arc<RwLock<Config>>,
    /// Live log ring buffer backing `/rest/system/log`.
    pub live_logs: LiveLogBuffer,
    /// Event bus backing `/rest/events`.
    pub events: EventBus,
    /// Optional path to an external Syncthing `gui/default/` asset directory.
    pub gui_assets_dir: Option<PathBuf>,
}

impl ApiState {
    /// Constructs a new [`ApiState`] with default empty event bus and current timestamp.
    #[must_use]
    pub fn new(my_id: DeviceId, config: Config, live_logs: LiveLogBuffer) -> Self {
        Self {
            my_id,
            started_at: Instant::now(),
            config: Arc::new(RwLock::new(config)),
            live_logs,
            events: EventBus::new(1024),
            gui_assets_dir: None,
        }
    }

    /// Sets an external `gui/default/` directory to serve instead of the embedded Web UI.
    #[must_use]
    pub fn with_gui_assets(mut self, dir: PathBuf) -> Self {
        self.gui_assets_dir = Some(dir);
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
/// and the Web UI on `/`.
pub fn build_router(state: ApiState) -> Router {
    let rest = Router::new()
        .route("/system/ping", get(ping).post(ping))
        .route("/system/status", get(system_status))
        .route("/system/version", get(system_version))
        .route("/system/log", get(system_log))
        .route("/system/connections", get(system_connections))
        .route("/config", get(get_config).put(put_config))
        .route("/config/folders", get(get_folders))
        .route("/config/devices", get(get_devices))
        .route("/config/gui", get(get_gui))
        .route("/config/options", get(get_options))
        .route("/db/status", get(db_status))
        .route("/db/scan", post(db_scan))
        .route("/svc/deviceid", get(svc_deviceid))
        .route("/events", get(get_events))
        .route("/oxisync/conflicts", get(list_conflicts))
        .route("/oxisync/conflicts/resolve", post(resolve_conflict_api))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));

    Router::new()
        .route("/", get(serve_index))
        .nest("/rest", rest)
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

async fn serve_index(State(state): State<ApiState>) -> Response {
    if let Some(dir) = &state.gui_assets_dir {
        let index = dir.join("index.html");
        if let Ok(content) = std::fs::read_to_string(index) {
            return Html(content).into_response();
        }
    }
    Html(EMBEDDED_INDEX_HTML.to_owned()).into_response()
}

async fn ping() -> Json<Value> {
    Json(json!({ "ping": "pong" }))
}

async fn system_status(State(state): State<ApiState>) -> Json<Value> {
    Json(json!({
        "myID": state.my_id.to_canonical_string(),
        "uptime": state.started_at.elapsed().as_secs(),
        "alloc": 0,
        "sys": 0,
        "goroutines": 0,
        "tilde": std::env::var("HOME").unwrap_or_default(),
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

async fn system_connections() -> Json<Value> {
    Json(json!({
        "connections": {},
        "total": { "inBytesTotal": 0, "outBytesTotal": 0, "paused": false }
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
        }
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

async fn put_config(State(state): State<ApiState>, Json(body): Json<Value>) -> Response {
    if let Ok(mut cfg) = state.config.write()
        && let Some(theme) = body
            .get("gui")
            .and_then(|g| g.get("theme"))
            .and_then(Value::as_str)
    {
        cfg.gui.theme = theme.to_owned();
    }
    let _ = state.events.publish("ConfigSaved", json!({}));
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

async fn get_devices(State(state): State<ApiState>) -> Json<Value> {
    let v = state
        .config
        .read()
        .ok()
        .and_then(|c| config_to_json(&c).get("devices").cloned())
        .unwrap_or_else(|| json!([]));
    Json(v)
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

async fn db_status(Query(params): Query<HashMap<String, String>>) -> Json<Value> {
    let folder = params.get("folder").cloned().unwrap_or_default();
    Json(json!({
        "folder": folder,
        "state": "idle",
        "globalFiles": 0,
        "localFiles": 0,
        "needFiles": 0,
        "inSyncFiles": 0,
    }))
}

async fn db_scan(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let folder = params.get("folder").cloned().unwrap_or_default();
    let _ = state.events.publish(
        "StateChanged",
        json!({ "folder": folder, "from": "idle", "to": "scanning" }),
    );
    (StatusCode::OK, Json(json!({ "status": "scheduled" }))).into_response()
}

async fn svc_deviceid(Query(params): Query<HashMap<String, String>>) -> Json<Value> {
    let raw = params.get("id").map(String::as_str).unwrap_or("");
    match DeviceId::parse(raw) {
        Ok(id) => Json(json!({ "id": id.to_canonical_string() })),
        Err(err) => Json(json!({ "error": err.to_string() })),
    }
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
