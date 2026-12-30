//! Live OxiSync daemon coordinating REST/Web-UI, mTLS BEP listener,
//! outbound peer dialer, local LAN discovery, SQLite metadata store,
//! and filesystem scanning/watching.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxisync_api::{ApiState, ConnectionStatus, FolderRuntimeStatus, RuntimeSnapshot, build_router};
use oxisync_config::{Config, DeviceConfig, FolderConfig, IgnoreMatcher};
use oxisync_db::MetadataStore;
use oxisync_discovery::{
    Announce, DiscoveryCache, LOCAL_DISCOVERY_PORT, recv_announce, send_announce,
};
use oxisync_engine::{
    SyncAction, handle_block_request, plan_folder_sync, pull_file_blocks, scan_with_versions,
    short_device_id,
};
use oxisync_fs::{FolderWatcher, safe_join};
use oxisync_identity::DeviceId;
use oxisync_log::{Level, LiveLogBuffer, LogEntry, now_unix_ms};
use oxisync_net::{BepConnection, BepTcpListener, TlsIdentity, connect_tcp};
use oxisync_proto::{
    BepMessage, Close, ClusterConfig, Compression as ProtoCompression, Device as ProtoDevice,
    FileInfo, FileInfoType, Folder as ProtoFolder, Hello, Index, MessageCompression,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UdpSocket;
use tokio::sync::{Mutex, mpsc, watch};

/// Configuration options for [`run_daemon`].
#[derive(Debug, Clone)]
pub struct DaemonOptions {
    /// Home directory holding `cert.pem`, `key.pem`, `config.xml`, and `index.sqlite`.
    pub home_dir: PathBuf,
    /// Path to `config.xml`.
    pub config_path: PathBuf,
    /// Path to `cert.pem`.
    pub cert_path: PathBuf,
    /// Path to `key.pem`.
    pub key_path: PathBuf,
    /// Path to SQLite metadata index.
    pub db_path: PathBuf,
    /// Optional override for GUI bind address (`host:port`).
    pub gui_addr_override: Option<String>,
    /// Optional override for BEP TCP listener address (`host:port`).
    pub bep_addr_override: Option<String>,
    /// Optional path to external Syncthing `gui/default/` assets.
    pub gui_assets: Option<PathBuf>,
    /// Disables local UDP LAN discovery when `true`.
    pub disable_discovery: bool,
}

type LocalIndexMap = Arc<RwLock<HashMap<String, Vec<FileInfo>>>>;

#[derive(Clone)]
struct DaemonCtx {
    identity: Arc<TlsIdentity>,
    config: Arc<RwLock<Config>>,
    runtime: Arc<RwLock<RuntimeSnapshot>>,
    live_logs: LiveLogBuffer,
    events: oxisync_api::EventBus,
    store: Arc<Mutex<MetadataStore>>,
    local_index: LocalIndexMap,
    discovery: Arc<RwLock<DiscoveryCache>>,
    scan_tx: mpsc::UnboundedSender<String>,
}

fn push_log(buf: &LiveLogBuffer, level: Level, target: &str, msg: String) {
    buf.push(LogEntry {
        timestamp_ms: now_unix_ms(),
        level,
        target: target.to_owned(),
        context: None,
        message: msg,
    });
}

fn now_unix_s() -> i64 {
    i64::try_from(now_unix_ms() / 1000).unwrap_or(0)
}

fn timestamp_string() -> String {
    format!("{}", now_unix_s())
}

fn parse_bep_listen_addr(cfg: &Config, override_addr: Option<&str>) -> SocketAddr {
    if let Some(raw) = override_addr
        && let Ok(addr) = raw.trim_start_matches("tcp://").parse::<SocketAddr>()
    {
        return addr;
    }
    for entry in &cfg.options.listen_addresses {
        if entry == "default" {
            return SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 22000);
        }
        if let Some(stripped) = entry.strip_prefix("tcp://")
            && let Ok(addr) = stripped.parse::<SocketAddr>()
        {
            return addr;
        }
        if let Ok(addr) = entry.parse::<SocketAddr>() {
            return addr;
        }
    }
    SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 22000)
}

fn parse_tcp_addr(raw: &str) -> Option<SocketAddr> {
    let trimmed = raw.trim();
    if let Some(stripped) = trimmed.strip_prefix("tcp://") {
        return stripped.parse::<SocketAddr>().ok();
    }
    if trimmed == "dynamic" || trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<SocketAddr>().ok()
}

fn load_or_create_config(path: &Path, my_id: DeviceId) -> Result<Config, String> {
    if path.exists() {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        return Config::from_xml(&raw).map_err(|e| e.to_string());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut cfg = Config::default();
    cfg.devices.push(DeviceConfig {
        id: my_id,
        name: "oxisync".to_owned(),
        addresses: vec!["dynamic".to_owned()],
        compression: oxisync_config::Compression::Metadata,
        introducer: false,
        paused: false,
        untrusted: false,
        auto_accept_folders: false,
        max_send_kbps: 0,
        max_recv_kbps: 0,
        num_connections: 0,
    });
    let xml = cfg.to_xml().map_err(|e| e.to_string())?;
    std::fs::write(path, xml.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(cfg)
}

/// Runs the complete OxiSync daemon until Ctrl+C.
///
/// # Errors
/// Returns an error string if identity bootstrap, config parsing, DB open, or GUI bind fails.
pub fn run_daemon(opts: DaemonOptions) -> Result<(), String> {
    std::fs::create_dir_all(&opts.home_dir)
        .map_err(|e| format!("cannot create {}: {e}", opts.home_dir.display()))?;
    let identity = Arc::new(
        TlsIdentity::load_or_generate(&opts.cert_path, &opts.key_path)
            .map_err(|e| e.to_string())?,
    );
    let my_id = identity.device_id;
    let cfg = load_or_create_config(&opts.config_path, my_id)?;

    let gui_addr_str = opts
        .gui_addr_override
        .clone()
        .unwrap_or_else(|| cfg.gui.address.clone());
    let gui_bind: SocketAddr = gui_addr_str
        .parse()
        .map_err(|e| format!("invalid GUI bind address '{gui_addr_str}': {e}"))?;
    let bep_bind = parse_bep_listen_addr(&cfg, opts.bep_addr_override.as_deref());
    let discovery_enabled = !opts.disable_discovery && cfg.options.local_announce_enabled;
    let discovery_port = if cfg.options.local_announce_port == 0 {
        LOCAL_DISCOVERY_PORT
    } else {
        cfg.options.local_announce_port
    };

    let store = Arc::new(Mutex::new(
        MetadataStore::open(&opts.db_path).map_err(|e| e.to_string())?,
    ));
    let live_logs = LiveLogBuffer::new(2048);
    let runtime = Arc::new(RwLock::new(RuntimeSnapshot::default()));
    let (scan_tx, scan_rx) = mpsc::unbounded_channel::<String>();

    let mut api_state = ApiState::new(my_id, cfg, live_logs.clone())
        .with_config_path(opts.config_path.clone())
        .with_runtime(Arc::clone(&runtime))
        .with_scan_trigger(scan_tx.clone());
    if let Some(assets) = opts.gui_assets {
        api_state = api_state.with_gui_assets(assets);
    }

    let ctx = DaemonCtx {
        identity,
        config: Arc::clone(&api_state.config),
        runtime,
        live_logs,
        events: api_state.events.clone(),
        store,
        local_index: Arc::new(RwLock::new(HashMap::new())),
        discovery: Arc::new(RwLock::new(DiscoveryCache::new(120_000))),
        scan_tx,
    };

    let app = build_router(api_state);
    let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let gui_listener = tokio::net::TcpListener::bind(gui_bind)
            .await
            .map_err(|e| format!("failed to bind GUI on {gui_bind}: {e}"))?;
        let bep_listener = BepTcpListener::bind(bep_bind, &ctx.identity, None)
            .await
            .map_err(|e| format!("failed to bind BEP on {bep_bind}: {e}"))?;
        let actual_bep_addr = bep_listener.local_addr().unwrap_or(bep_bind);

        push_log(
            &ctx.live_logs,
            Level::Info,
            "oxisync_daemon",
            format!("started id={my_id} gui=http://{gui_bind} bep={actual_bep_addr}"),
        );
        println!("oxisync listening on http://{gui_bind} (BEP {actual_bep_addr}, id {my_id})");

        // Initial synchronous scan before accepting peers.
        scan_all_folders(&ctx, None).await;
        spawn_folder_watchers(&ctx);

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let api_task = tokio::spawn(async move {
            let _ = axum::serve(gui_listener, app).await;
        });

        let scanner_ctx = ctx.clone();
        let scanner_shutdown = shutdown_rx.clone();
        let scanner_task = tokio::spawn(async move {
            run_scanner_loop(scanner_ctx, scan_rx, scanner_shutdown).await;
        });

        let disc_ctx = ctx.clone();
        let disc_shutdown = shutdown_rx.clone();
        let disc_task = if discovery_enabled {
            Some(tokio::spawn(async move {
                run_discovery_loop(
                    disc_ctx,
                    discovery_port,
                    actual_bep_addr.port(),
                    disc_shutdown,
                )
                .await;
            }))
        } else {
            None
        };

        let accept_ctx = ctx.clone();
        let accept_shutdown = shutdown_rx.clone();
        let accept_task = tokio::spawn(async move {
            run_bep_accept_loop(accept_ctx, bep_listener, accept_shutdown).await;
        });

        let dial_ctx = ctx.clone();
        let dial_shutdown = shutdown_rx;
        let dial_task = tokio::spawn(async move {
            run_peer_dial_loop(dial_ctx, dial_shutdown).await;
        });

        let _ = tokio::signal::ctrl_c().await;
        push_log(
            &ctx.live_logs,
            Level::Info,
            "oxisync_daemon",
            "shutdown requested".to_owned(),
        );
        let _ = shutdown_tx.send(true);
        api_task.abort();
        scanner_task.abort();
        accept_task.abort();
        dial_task.abort();
        if let Some(t) = disc_task {
            t.abort();
        }
        Ok(())
    })
}

fn load_ignores(folder_root: &Path) -> IgnoreMatcher {
    let ignore_path = folder_root.join(".stignore");
    if ignore_path.exists()
        && let Ok(matcher) = IgnoreMatcher::from_file(&ignore_path)
    {
        return matcher;
    }
    IgnoreMatcher::default()
}

async fn scan_all_folders(ctx: &DaemonCtx, target_folder: Option<&str>) {
    let folders: Vec<FolderConfig> = ctx
        .config
        .read()
        .map(|c| c.folders.clone())
        .unwrap_or_default();
    let my_id = ctx.identity.device_id;
    let short_id = short_device_id(my_id.as_bytes());
    let now_s = now_unix_s();
    let stamp = timestamp_string();

    for folder in folders {
        if let Some(only) = target_folder
            && !only.is_empty()
            && only != folder.id
        {
            continue;
        }
        if folder.paused {
            if let Ok(mut rt) = ctx.runtime.write() {
                rt.folders.insert(
                    folder.id.clone(),
                    FolderRuntimeStatus {
                        state: "paused".to_owned(),
                        ..FolderRuntimeStatus::default()
                    },
                );
            }
            continue;
        }

        let root = PathBuf::from(&folder.path);
        let ignores = load_ignores(&root);
        let marker = folder.marker_name.clone();
        let scan_res = tokio::task::spawn_blocking(move || {
            scan_with_versions(&root, &marker, &ignores, short_id, 0)
        })
        .await;

        match scan_res {
            Ok(Ok(files)) => {
                let mut local_files = 0u64;
                let mut local_bytes = 0u64;
                for f in &files {
                    if !f.deleted && f.file_type == FileInfoType::File {
                        local_files = local_files.saturating_add(1);
                        let sz = u64::try_from(f.size.max(0)).unwrap_or(0);
                        local_bytes = local_bytes.saturating_add(sz);
                    }
                }
                {
                    let mut store = ctx.store.lock().await;
                    let _ = store.upsert_batch(&folder.id, my_id, &files, now_s);
                }
                if let Ok(mut idx) = ctx.local_index.write() {
                    idx.insert(folder.id.clone(), files);
                }
                if let Ok(mut rt) = ctx.runtime.write() {
                    let entry = rt.folders.entry(folder.id.clone()).or_default();
                    entry.state = "idle".to_owned();
                    entry.local_files = local_files;
                    entry.local_bytes = local_bytes;
                    entry.global_files = entry.global_files.max(local_files);
                    entry.global_bytes = entry.global_bytes.max(local_bytes);
                    entry.in_sync_files = local_files;
                    entry.in_sync_bytes = local_bytes;
                    entry.errors = 0;
                    entry.last_scan = stamp.clone();
                }
            }
            Ok(Err(err)) => {
                push_log(
                    &ctx.live_logs,
                    Level::Warn,
                    "oxisync_fs",
                    format!("scan failed for '{}': {err}", folder.id),
                );
                if let Ok(mut rt) = ctx.runtime.write() {
                    let entry = rt.folders.entry(folder.id.clone()).or_default();
                    entry.state = "error".to_owned();
                    entry.errors = 1;
                    entry.last_scan = stamp.clone();
                }
            }
            Err(err) => {
                push_log(
                    &ctx.live_logs,
                    Level::Error,
                    "oxisync_fs",
                    format!("scan task join error for '{}': {err}", folder.id),
                );
            }
        }
    }
}

fn spawn_folder_watchers(ctx: &DaemonCtx) {
    let folders: Vec<FolderConfig> = ctx
        .config
        .read()
        .map(|c| c.folders.clone())
        .unwrap_or_default();
    for folder in folders {
        if !folder.fs_watcher_enabled || folder.paused {
            continue;
        }
        let root = PathBuf::from(&folder.path);
        if !root.is_dir() {
            continue;
        }
        let tx = ctx.scan_tx.clone();
        let fid = folder.id.clone();
        let ignores = load_ignores(&root);
        let _ = std::thread::Builder::new()
            .name(format!("watch-{fid}"))
            .spawn(move || {
                let Ok(watcher) = FolderWatcher::start(&root, ignores) else {
                    return;
                };
                loop {
                    if watcher.recv_changed_path(Duration::from_secs(30)).is_some()
                        && tx.send(fid.clone()).is_err()
                    {
                        break;
                    }
                }
            });
    }
}

async fn run_scanner_loop(
    ctx: DaemonCtx,
    mut scan_rx: mpsc::UnboundedReceiver<String>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut periodic = tokio::time::interval(Duration::from_secs(30));
    periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            maybe_fid = scan_rx.recv() => {
                if let Some(fid) = maybe_fid {
                    let target = if fid.is_empty() { None } else { Some(fid.as_str()) };
                    scan_all_folders(&ctx, target).await;
                } else {
                    break;
                }
            }
            _ = periodic.tick() => {
                if !ctx.runtime.read().is_ok_and(|r| r.paused_global) {
                    scan_all_folders(&ctx, None).await;
                }
            }
        }
    }
}

async fn run_discovery_loop(
    ctx: DaemonCtx,
    port: u16,
    bep_port: u16,
    mut shutdown: watch::Receiver<bool>,
) {
    let bind = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
    let Ok(socket) = UdpSocket::bind(bind).await else {
        push_log(
            &ctx.live_logs,
            Level::Warn,
            "oxisync_discovery",
            format!("could not bind UDP discovery on {bind}; continuing without LAN discovery"),
        );
        return;
    };
    let _ = socket.set_broadcast(true);
    let bcast = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port);
    let instance_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_nanos() & 0x7FFF_FFFF_FFFF_FFFF).unwrap_or(1))
        .unwrap_or(1);
    let my_id = ctx.identity.device_id;
    let announce = Announce {
        id: my_id,
        addresses: vec![format!("tcp://0.0.0.0:{bep_port}")],
        instance_id,
    };
    let _ = send_announce(&socket, bcast, &announce).await;

    let mut tick = tokio::time::interval(Duration::from_secs(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tick.tick() => {
                let _ = send_announce(&socket, bcast, &announce).await;
                if let Ok(mut cache) = ctx.discovery.write() {
                    cache.prune_expired(now_unix_ms());
                }
            }
            res = recv_announce(&socket) => {
                if let Ok((src, peer_ann)) = res {
                    let peer_id = peer_ann.id;
                    if peer_id == my_id {
                        continue;
                    }
                    let mut resolved = Vec::new();
                    for raw in &peer_ann.addresses {
                        if let Some(port_str) = raw.rsplit(':').next()
                            && let Ok(p) = port_str.parse::<u16>()
                        {
                            resolved.push(format!("tcp://{}:{p}", src.ip()));
                        } else {
                            resolved.push(raw.clone());
                        }
                    }
                    if let Ok(mut cache) = ctx.discovery.write() {
                        let stored = Announce {
                            id: peer_id,
                            addresses: resolved.clone(),
                            instance_id: peer_ann.instance_id,
                        };
                        let _ = cache.record(&stored, now_unix_ms());
                    }
                    if let Ok(mut rt) = ctx.runtime.write() {
                        rt.discovered_peers.insert(peer_id.to_canonical_string(), resolved);
                    }
                }
            }
        }
    }
}

fn shared_folders_for_peer(cfg: &Config, peer_id: DeviceId) -> Vec<FolderConfig> {
    cfg.folders
        .iter()
        .filter(|f| !f.paused && f.devices.iter().any(|d| d.id == peer_id))
        .cloned()
        .collect()
}

fn build_cluster_config(
    my_id: DeviceId,
    peer_id: DeviceId,
    folders: &[FolderConfig],
) -> ClusterConfig {
    ClusterConfig {
        folders: folders
            .iter()
            .map(|f| ProtoFolder {
                id: f.id.clone(),
                label: f.label.clone(),
                read_only: false,
                ignore_permissions: true,
                ignore_delete: false,
                disable_temp_indexes: true,
                paused: false,
                devices: vec![
                    ProtoDevice {
                        id: my_id.as_bytes().to_vec(),
                        name: "oxisync".to_owned(),
                        addresses: Vec::new(),
                        compression: ProtoCompression::Metadata,
                        cert_name: String::new(),
                        max_sequence: 0,
                        introducer: false,
                        index_id: 1,
                        skip_introduction_removals: false,
                        encryption_password_token: Vec::new(),
                    },
                    ProtoDevice {
                        id: peer_id.as_bytes().to_vec(),
                        name: String::new(),
                        addresses: Vec::new(),
                        compression: ProtoCompression::Metadata,
                        cert_name: String::new(),
                        max_sequence: 0,
                        introducer: false,
                        index_id: 0,
                        skip_introduction_removals: false,
                        encryption_password_token: Vec::new(),
                    },
                ],
            })
            .collect(),
        secondary: false,
    }
}

fn is_peer_allowed(cfg: &Config, peer_id: DeviceId) -> bool {
    cfg.devices.iter().any(|d| d.id == peer_id && !d.paused)
}

async fn run_bep_accept_loop(
    ctx: DaemonCtx,
    listener: BepTcpListener,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            res = listener.accept() => {
                match res {
                    Ok((peer_id, conn)) => {
                        let ctx_c = ctx.clone();
                        tokio::spawn(async move {
                            let _ = handle_peer_session(&ctx_c, peer_id, conn, "tcp-server").await;
                        });
                    }
                    Err(err) => {
                        push_log(
                            &ctx.live_logs,
                            Level::Warn,
                            "oxisync_net",
                            format!("BEP accept error: {err}"),
                        );
                    }
                }
            }
        }
    }
}

async fn run_peer_dial_loop(ctx: DaemonCtx, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let my_id = ctx.identity.device_id;

    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tick.tick() => {
                if ctx.runtime.read().is_ok_and(|r| r.paused_global) {
                    continue;
                }
                let devices: Vec<DeviceConfig> = ctx
                    .config
                    .read()
                    .map(|c| c.devices.iter().filter(|d| d.id != my_id && !d.paused).cloned().collect())
                    .unwrap_or_default();

                for dev in devices {
                    let already_connected = ctx
                        .runtime
                        .read()
                        .is_ok_and(|r| r.connections.get(&dev.id.to_canonical_string()).is_some_and(|c| c.connected));
                    if already_connected {
                        continue;
                    }
                    let mut candidate_addrs: Vec<SocketAddr> = dev
                        .addresses
                        .iter()
                        .filter_map(|a| parse_tcp_addr(a))
                        .collect();
                    if let Ok(cache) = ctx.discovery.read() {
                        for a in cache.lookup(&dev.id, now_unix_ms()) {
                            if let Some(sa) = parse_tcp_addr(a)
                                && !candidate_addrs.contains(&sa)
                            {
                                candidate_addrs.push(sa);
                            }
                        }
                    }

                    for addr in candidate_addrs {
                        if let Ok(Ok(conn)) = tokio::time::timeout(
                            Duration::from_secs(3),
                            connect_tcp(addr, dev.id, &ctx.identity),
                        )
                        .await
                        {
                            let ctx_c = ctx.clone();
                            let _ = handle_peer_session(&ctx_c, dev.id, conn, "tcp-client").await;
                            break;
                        }
                    }
                }
            }
        }
    }
}

async fn handle_peer_session<S: AsyncRead + AsyncWrite + Unpin>(
    ctx: &DaemonCtx,
    peer_id: DeviceId,
    mut conn: BepConnection<S>,
    conn_type: &str,
) -> Result<(), String> {
    if ctx.runtime.read().is_ok_and(|r| r.paused_global) {
        let _ = conn
            .send_message(
                &BepMessage::Close(Close {
                    reason: "paused".to_owned(),
                }),
                MessageCompression::None,
            )
            .await;
        return Ok(());
    }
    let (allowed, shared) = ctx
        .config
        .read()
        .map(|c| {
            (
                is_peer_allowed(&c, peer_id),
                shared_folders_for_peer(&c, peer_id),
            )
        })
        .unwrap_or((false, Vec::new()));
    if !allowed {
        push_log(
            &ctx.live_logs,
            Level::Warn,
            "oxisync_net",
            format!("rejected unconfigured/paused peer {peer_id}"),
        );
        return Ok(());
    }

    let peer_key = peer_id.to_canonical_string();
    let local_hello = Hello {
        device_name: "oxisync".to_owned(),
        client_name: "oxisync".to_owned(),
        client_version: format!("v{}", env!("CARGO_PKG_VERSION")),
    };
    conn.send_hello(&local_hello)
        .await
        .map_err(|e| e.to_string())?;
    let peer_hello = tokio::time::timeout(Duration::from_secs(10), conn.recv_hello())
        .await
        .map_err(|_| "hello timeout".to_owned())?
        .map_err(|e| e.to_string())?;

    let cluster_cfg = build_cluster_config(ctx.identity.device_id, peer_id, &shared);
    conn.send_message(
        &BepMessage::ClusterConfig(cluster_cfg),
        MessageCompression::None,
    )
    .await
    .map_err(|e| e.to_string())?;
    let _peer_cc = tokio::time::timeout(Duration::from_secs(10), conn.recv_message())
        .await
        .map_err(|_| "cluster config timeout".to_owned())?
        .map_err(|e| e.to_string())?;

    let stamp = timestamp_string();
    if let Ok(mut rt) = ctx.runtime.write() {
        rt.connections.insert(
            peer_key.clone(),
            ConnectionStatus {
                address: conn_type.to_owned(),
                at: stamp.clone(),
                client_version: peer_hello.client_version.clone(),
                connected: true,
                crypto: "TLS1.3".to_owned(),
                in_bytes_total: 0,
                out_bytes_total: 0,
                paused: false,
                started_at: stamp,
                r#type: conn_type.to_owned(),
            },
        );
    }
    ctx.events.publish(
        "DeviceConnected",
        serde_json::json!({ "id": peer_key, "clientName": peer_hello.client_name }),
    );

    let result = sync_shared_folders(ctx, peer_id, &mut conn, &shared).await;

    if let Ok(mut rt) = ctx.runtime.write()
        && let Some(entry) = rt.connections.get_mut(&peer_key)
    {
        entry.connected = false;
        entry.at = timestamp_string();
    }
    ctx.events
        .publish("DeviceDisconnected", serde_json::json!({ "id": peer_key }));
    result
}

async fn sync_shared_folders<S: AsyncRead + AsyncWrite + Unpin>(
    ctx: &DaemonCtx,
    peer_id: DeviceId,
    conn: &mut BepConnection<S>,
    shared: &[FolderConfig],
) -> Result<(), String> {
    if shared.is_empty() {
        return Ok(());
    }
    let mut folder_roots: HashMap<String, PathBuf> = HashMap::new();
    for folder in shared {
        folder_roots.insert(folder.id.clone(), PathBuf::from(&folder.path));
        let local_files = ctx
            .local_index
            .read()
            .ok()
            .and_then(|m| m.get(&folder.id).cloned())
            .unwrap_or_default();
        conn.send_message(
            &BepMessage::Index(Index {
                folder: folder.id.clone(),
                files: local_files,
            }),
            MessageCompression::None,
        )
        .await
        .map_err(|e| e.to_string())?;
    }

    let mut next_req_id = 1i32;
    let mut requests_served = 0usize;
    let mut pulled_any = false;
    let idle_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut deadline = idle_deadline;

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(Ok(msg)) = tokio::time::timeout(remaining, conn.recv_message()).await else {
            break;
        };
        match msg {
            BepMessage::Index(idx) | BepMessage::IndexUpdate(idx) => {
                deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                let Some(folder) = shared.iter().find(|f| f.id == idx.folder) else {
                    continue;
                };
                let remote_files = idx.files;
                {
                    let mut store = ctx.store.lock().await;
                    let _ = store.upsert_batch(&folder.id, peer_id, &remote_files, now_unix_s());
                }
                let local_files = ctx
                    .local_index
                    .read()
                    .ok()
                    .and_then(|m| m.get(&folder.id).cloned())
                    .unwrap_or_default();
                let root = PathBuf::from(&folder.path);
                let actions = plan_folder_sync(&local_files, &remote_files, folder.folder_type);
                for action in actions {
                    match action {
                        SyncAction::CreateDir { name, .. } => {
                            if let Ok(p) = safe_join(&root, &name) {
                                let _ = std::fs::create_dir_all(p);
                                pulled_any = true;
                            }
                        }
                        SyncAction::PullFile { remote, .. }
                        | SyncAction::ResolveConflict { remote, .. } => {
                            if remote.file_type == FileInfoType::File {
                                if let Err(err) = pull_file_blocks(
                                    conn,
                                    &folder.id,
                                    &root,
                                    &remote,
                                    &mut next_req_id,
                                    &mut requests_served,
                                )
                                .await
                                {
                                    push_log(
                                        &ctx.live_logs,
                                        Level::Warn,
                                        "oxisync_engine",
                                        format!("pull failed for '{}': {err}", remote.name),
                                    );
                                } else {
                                    pulled_any = true;
                                    if let Ok(mut rt) = ctx.runtime.write()
                                        && let Some(c) =
                                            rt.connections.get_mut(&peer_id.to_canonical_string())
                                    {
                                        c.in_bytes_total = c.in_bytes_total.saturating_add(
                                            u64::try_from(remote.size.max(0)).unwrap_or(0),
                                        );
                                    }
                                    push_log(
                                        &ctx.live_logs,
                                        Level::Info,
                                        "oxisync_engine",
                                        format!(
                                            "pulled '{}/{}' from {peer_id}",
                                            folder.id, remote.name
                                        ),
                                    );
                                }
                            }
                        }
                        SyncAction::DeleteFile { name, .. } => {
                            if let Ok(p) = safe_join(&root, &name)
                                && p.is_file()
                            {
                                let _ = std::fs::remove_file(p);
                                pulled_any = true;
                            }
                        }
                        SyncAction::KeepLocal { .. } => {}
                    }
                }
                if pulled_any {
                    scan_all_folders(ctx, Some(&folder.id)).await;
                }
            }
            BepMessage::Request(req) => {
                deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                if let Some(root) = folder_roots.get(&req.folder) {
                    let resp = handle_block_request(root, &req);
                    let out_bytes = u64::try_from(resp.data.len()).unwrap_or(0);
                    requests_served = requests_served.saturating_add(1);
                    conn.send_message(&BepMessage::Response(resp), MessageCompression::None)
                        .await
                        .map_err(|e| e.to_string())?;
                    if let Ok(mut rt) = ctx.runtime.write()
                        && let Some(c) = rt.connections.get_mut(&peer_id.to_canonical_string())
                    {
                        c.out_bytes_total = c.out_bytes_total.saturating_add(out_bytes);
                    }
                }
            }
            BepMessage::Ping | BepMessage::DownloadProgress(_) => {}
            BepMessage::Close(_) => break,
            _ => {}
        }
    }

    let _ = conn
        .send_message(
            &BepMessage::Close(Close {
                reason: "sync cycle complete".to_owned(),
            }),
            MessageCompression::None,
        )
        .await;
    Ok(())
}
