//! Syncthing-compatible `config.xml` (v1 & v2) reader and writer.

use std::fmt::Write as _;

use oxisync_identity::DeviceId;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};

use crate::ConfigError;

/// Syncthing folder synchronization mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FolderType {
    /// Bidirectional synchronization.
    #[default]
    SendReceive,
    /// Only advertise local changes.
    SendOnly,
    /// Only pull remote changes.
    ReceiveOnly,
    /// Store encrypted blocks from untrusted peers.
    ReceiveEncrypted,
}

impl FolderType {
    fn from_xml(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sendonly" => Self::SendOnly,
            "receiveonly" => Self::ReceiveOnly,
            "receiveencrypted" => Self::ReceiveEncrypted,
            _ => Self::SendReceive,
        }
    }

    const fn as_xml(self) -> &'static str {
        match self {
            Self::SendReceive => "sendreceive",
            Self::SendOnly => "sendonly",
            Self::ReceiveOnly => "receiveonly",
            Self::ReceiveEncrypted => "receiveencrypted",
        }
    }
}

/// BEP metadata/block compression preference per peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// Compress metadata messages only.
    #[default]
    Metadata,
    /// Disable compression.
    Never,
    /// Compress metadata and data blocks.
    Always,
}

impl Compression {
    fn from_xml(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "never" => Self::Never,
            "always" => Self::Always,
            _ => Self::Metadata,
        }
    }

    const fn as_xml(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Never => "never",
            Self::Always => "always",
        }
    }
}

/// Device reference inside a folder definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderDeviceConfig {
    /// Peer Device ID.
    pub id: DeviceId,
    /// Optional password used for `ReceiveEncrypted` sharing.
    pub encryption_password: String,
    /// Device that introduced this association, if any.
    pub introduced_by: String,
}

/// Folder versioning configuration (`.stversions`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VersioningConfig {
    /// Strategy name (`""`, `"simple"`, `"staggered"`, `"trashcan"`, `"external"`).
    pub kind: String,
    /// Cleanup interval in seconds.
    pub cleanup_interval_s: u32,
    /// Key-value parameters (`keep`, `maxAge`, `cleanoutDays`, `command`, ...).
    pub params: Vec<(String, String)>,
}

/// Synchronized folder entry in `config.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderConfig {
    /// Stable folder identifier.
    pub id: String,
    /// Human-readable label.
    pub label: String,
    /// Filesystem path.
    pub path: String,
    /// Sync direction / encryption mode.
    pub folder_type: FolderType,
    /// Periodic full rescan interval in seconds.
    pub rescan_interval_s: u32,
    /// Whether the filesystem watcher is enabled.
    pub fs_watcher_enabled: bool,
    /// Coalescing delay for filesystem watcher events in seconds.
    pub fs_watcher_delay_s: u32,
    /// Ignore file permission bits.
    pub ignore_perms: bool,
    /// Whether the folder is paused.
    pub paused: bool,
    /// Maximum kept conflict copies per file.
    pub max_conflicts: i32,
    /// Folder marker name (default `.stfolder`).
    pub marker_name: String,
    /// Devices sharing this folder.
    pub devices: Vec<FolderDeviceConfig>,
    /// File versioning configuration.
    pub versioning: VersioningConfig,
}

impl Default for FolderConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            path: String::new(),
            folder_type: FolderType::SendReceive,
            rescan_interval_s: 3600,
            fs_watcher_enabled: true,
            fs_watcher_delay_s: 10,
            ignore_perms: false,
            paused: false,
            max_conflicts: 10,
            marker_name: ".stfolder".to_owned(),
            devices: Vec::new(),
            versioning: VersioningConfig::default(),
        }
    }
}

/// Known remote or local peer entry in `config.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceConfig {
    /// Cryptographic Device ID.
    pub id: DeviceId,
    /// Friendly display name.
    pub name: String,
    /// Configured peer addresses (e.g. `"dynamic"`, `"tcp://192.168.1.2:22000"`).
    pub addresses: Vec<String>,
    /// Compression preference.
    pub compression: Compression,
    /// Whether this peer acts as an introducer.
    pub introducer: bool,
    /// Whether this peer is paused.
    pub paused: bool,
    /// Whether this peer is marked as untrusted (encrypted folders only).
    pub untrusted: bool,
    /// Optional auto-accept folders flag.
    pub auto_accept_folders: bool,
    /// Per-device send rate limit (KiB/s, 0 = unlimited).
    pub max_send_kbps: u32,
    /// Per-device receive rate limit (KiB/s, 0 = unlimited).
    pub max_recv_kbps: u32,
    /// Number of parallel BEP connections (0 = default).
    pub num_connections: u32,
}

/// Web GUI & REST API settings in `config.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiConfig {
    /// Whether the Web GUI / REST server is enabled.
    pub enabled: bool,
    /// Whether HTTPS is enabled on the GUI listener.
    pub tls: bool,
    /// Bind address (e.g. `"127.0.0.1:8384"`).
    pub address: String,
    /// REST API key (`X-API-Key`).
    pub apikey: String,
    /// Optional Web UI theme name.
    pub theme: String,
    /// Optional HTTP Basic Auth username.
    pub user: String,
    /// Optional bcrypt/hashed HTTP Basic Auth password.
    pub password: String,
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            tls: false,
            address: "127.0.0.1:8384".to_owned(),
            apikey: String::new(),
            theme: "default".to_owned(),
            user: String::new(),
            password: String::new(),
        }
    }
}

/// Global Syncthing runtime options in `config.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionsConfig {
    /// Listen addresses (`tcp://...`, `quic://...`, `dynamic+https://...`).
    pub listen_addresses: Vec<String>,
    /// Global discovery servers (e.g. `"default"`).
    pub global_announce_servers: Vec<String>,
    /// Whether global discovery is enabled.
    pub global_announce_enabled: bool,
    /// Whether local LAN discovery is enabled.
    pub local_announce_enabled: bool,
    /// UDP port for IPv4 local discovery (default 21027).
    pub local_announce_port: u16,
    /// IPv6 multicast address for local discovery (default `"[ff12::8384]:21027"`).
    pub local_announce_mc_addr: String,
    /// Whether relays are enabled.
    pub relays_enabled: bool,
    /// Whether NAT traversal (UPnP/NAT-PMP/PCP) is enabled.
    pub nat_enabled: bool,
    /// Global send rate limit (KiB/s, 0 = unlimited).
    pub max_send_kbps: u32,
    /// Global receive rate limit (KiB/s, 0 = unlimited).
    pub max_recv_kbps: u32,
    /// Reconnection interval in seconds.
    pub reconnection_interval_s: u32,
}

impl Default for OptionsConfig {
    fn default() -> Self {
        Self {
            listen_addresses: vec!["default".to_owned()],
            global_announce_servers: vec!["default".to_owned()],
            global_announce_enabled: true,
            local_announce_enabled: true,
            local_announce_port: 21027,
            local_announce_mc_addr: "[ff12::8384]:21027".to_owned(),
            relays_enabled: true,
            nat_enabled: true,
            max_send_kbps: 0,
            max_recv_kbps: 0,
            reconnection_interval_s: 60,
        }
    }
}

/// Top-level Syncthing `config.xml` representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Syncthing configuration schema version (e.g. `37` in v1.27, `51` in v2.x).
    pub version: u32,
    /// Synchronized folders.
    pub folders: Vec<FolderConfig>,
    /// Configured local and remote devices.
    pub devices: Vec<DeviceConfig>,
    /// Web GUI and REST API settings.
    pub gui: GuiConfig,
    /// Global runtime options.
    pub options: OptionsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 37,
            folders: Vec::new(),
            devices: Vec::new(),
            gui: GuiConfig::default(),
            options: OptionsConfig::default(),
        }
    }
}

impl Config {
    /// Parses a Syncthing `config.xml` document (v1.x or v2.x). Unknown tags and
    /// attributes are safely skipped for forward compatibility.
    ///
    /// # Errors
    /// Returns [`ConfigError`] on malformed XML or invalid Device IDs.
    pub fn from_xml(xml: &str) -> Result<Self, ConfigError> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);

        let mut cfg = Self::default();
        let mut path: Vec<String> = Vec::new();
        let mut cur_folder: Option<FolderConfig> = None;
        let mut cur_folder_device: Option<FolderDeviceConfig> = None;
        let mut cur_device: Option<DeviceConfig> = None;
        let mut seen_listen_addr = false;
        let mut seen_global_server = false;

        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) => {
                    let name = tag_name(&e);
                    let in_defaults = path.iter().any(|p| p == "defaults");
                    match name.as_str() {
                        "configuration" => {
                            if let Some(v) = attr_str(&e, "version") {
                                cfg.version = v.parse::<u32>().unwrap_or(cfg.version);
                            }
                        }
                        "folder"
                            if !in_defaults
                                && path.last().map(String::as_str) == Some("configuration") =>
                        {
                            cur_folder = Some(parse_folder_attrs(&e));
                        }
                        "device"
                            if !in_defaults
                                && path.last().map(String::as_str) == Some("configuration") =>
                        {
                            cur_device = Some(parse_device_attrs(&e)?);
                        }
                        "device"
                            if cur_folder.is_some()
                                && path.last().map(String::as_str) == Some("folder") =>
                        {
                            cur_folder_device = Some(parse_folder_device_attrs(&e)?);
                        }
                        "versioning"
                            if cur_folder.is_some()
                                && path.last().map(String::as_str) == Some("folder") =>
                        {
                            if let Some(folder) = cur_folder.as_mut()
                                && let Some(kind) = attr_str(&e, "type")
                            {
                                folder.versioning.kind = kind;
                            }
                        }
                        "param"
                            if cur_folder.is_some()
                                && path.last().map(String::as_str) == Some("versioning") =>
                        {
                            if let Some(folder) = cur_folder.as_mut()
                                && let (Some(k), Some(v)) =
                                    (attr_str(&e, "key"), attr_str(&e, "val"))
                            {
                                folder.versioning.params.push((k, v));
                            }
                        }
                        "gui" if path.last().map(String::as_str) == Some("configuration") => {
                            parse_gui_attrs(&e, &mut cfg.gui);
                        }
                        _ => {}
                    }
                    path.push(name);
                }
                Ok(Event::Empty(e)) => {
                    let name = tag_name(&e);
                    let in_defaults = path.iter().any(|p| p == "defaults");
                    match name.as_str() {
                        "device"
                            if !in_defaults
                                && path.last().map(String::as_str) == Some("configuration") =>
                        {
                            cfg.devices.push(parse_device_attrs(&e)?);
                        }
                        "device"
                            if !in_defaults
                                && cur_folder.is_some()
                                && path.last().map(String::as_str) == Some("folder") =>
                        {
                            if let Some(folder) = cur_folder.as_mut() {
                                folder.devices.push(parse_folder_device_attrs(&e)?);
                            }
                        }
                        "param"
                            if cur_folder.is_some()
                                && path.last().map(String::as_str) == Some("versioning") =>
                        {
                            if let Some(folder) = cur_folder.as_mut()
                                && let (Some(k), Some(v)) =
                                    (attr_str(&e, "key"), attr_str(&e, "val"))
                            {
                                folder.versioning.params.push((k, v));
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Text(t)) => {
                    let text = t.as_ref().to_owned();
                    let parent = path.last().map(String::as_str).unwrap_or("");
                    let grand = if path.len() >= 2 {
                        path.get(path.len() - 2).map(String::as_str).unwrap_or("")
                    } else {
                        ""
                    };
                    let in_defaults = path.iter().any(|p| p == "defaults");
                    if in_defaults {
                        continue;
                    }

                    if let Some(fd) = cur_folder_device.as_mut() {
                        if parent == "encryptionPassword" {
                            fd.encryption_password = text;
                        }
                    } else if let Some(folder) = cur_folder.as_mut() {
                        match (grand, parent) {
                            ("folder", "paused") => folder.paused = parse_bool(&text),
                            ("folder", "maxConflicts") => {
                                folder.max_conflicts = text.parse().unwrap_or(folder.max_conflicts);
                            }
                            ("folder", "markerName") => folder.marker_name = text,
                            ("versioning", "cleanupIntervalS") => {
                                folder.versioning.cleanup_interval_s =
                                    text.parse().unwrap_or(folder.versioning.cleanup_interval_s);
                            }
                            _ => {}
                        }
                    } else if let Some(dev) = cur_device.as_mut() {
                        if grand == "device" {
                            match parent {
                                "address" => dev.addresses.push(text),
                                "paused" => dev.paused = parse_bool(&text),
                                "untrusted" => dev.untrusted = parse_bool(&text),
                                "autoAcceptFolders" => {
                                    dev.auto_accept_folders = parse_bool(&text);
                                }
                                "maxSendKbps" => {
                                    dev.max_send_kbps = text.parse().unwrap_or(dev.max_send_kbps);
                                }
                                "maxRecvKbps" => {
                                    dev.max_recv_kbps = text.parse().unwrap_or(dev.max_recv_kbps);
                                }
                                "numConnections" => {
                                    dev.num_connections =
                                        text.parse().unwrap_or(dev.num_connections);
                                }
                                _ => {}
                            }
                        }
                    } else if grand == "gui" {
                        match parent {
                            "address" => cfg.gui.address = text,
                            "apikey" => cfg.gui.apikey = text,
                            "theme" => cfg.gui.theme = text,
                            "user" => cfg.gui.user = text,
                            "password" => cfg.gui.password = text,
                            _ => {}
                        }
                    } else if grand == "options" {
                        match parent {
                            "listenAddress" => {
                                if !seen_listen_addr {
                                    cfg.options.listen_addresses.clear();
                                    seen_listen_addr = true;
                                }
                                cfg.options.listen_addresses.push(text);
                            }
                            "globalAnnounceServer" => {
                                if !seen_global_server {
                                    cfg.options.global_announce_servers.clear();
                                    seen_global_server = true;
                                }
                                cfg.options.global_announce_servers.push(text);
                            }
                            "globalAnnounceEnabled" => {
                                cfg.options.global_announce_enabled = parse_bool(&text);
                            }
                            "localAnnounceEnabled" => {
                                cfg.options.local_announce_enabled = parse_bool(&text);
                            }
                            "localAnnouncePort" => {
                                cfg.options.local_announce_port =
                                    text.parse().unwrap_or(cfg.options.local_announce_port);
                            }
                            "localAnnounceMCAddr" => cfg.options.local_announce_mc_addr = text,
                            "relaysEnabled" => cfg.options.relays_enabled = parse_bool(&text),
                            "natEnabled" => cfg.options.nat_enabled = parse_bool(&text),
                            "maxSendKbps" => {
                                cfg.options.max_send_kbps =
                                    text.parse().unwrap_or(cfg.options.max_send_kbps);
                            }
                            "maxRecvKbps" => {
                                cfg.options.max_recv_kbps =
                                    text.parse().unwrap_or(cfg.options.max_recv_kbps);
                            }
                            "reconnectionIntervalS" => {
                                cfg.options.reconnection_interval_s =
                                    text.parse().unwrap_or(cfg.options.reconnection_interval_s);
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Event::End(e)) => {
                    let name = tag_name_end(&e);
                    let popped = path.pop();
                    if popped.as_deref() == Some("device") && cur_folder_device.is_some() {
                        if let (Some(folder), Some(fd)) =
                            (cur_folder.as_mut(), cur_folder_device.take())
                        {
                            folder.devices.push(fd);
                        }
                    } else if popped.as_deref() == Some("folder")
                        && cur_folder.is_some()
                        && path.last().map(String::as_str) == Some("configuration")
                    {
                        if let Some(folder) = cur_folder.take() {
                            cfg.folders.push(folder);
                        }
                    } else if name == "device"
                        && cur_device.is_some()
                        && path.last().map(String::as_str) == Some("configuration")
                        && let Some(dev) = cur_device.take()
                    {
                        cfg.devices.push(dev);
                    }
                }
                Ok(Event::Eof) => break,
                Err(e) => return Err(ConfigError::Xml(e.to_string())),
                _ => {}
            }
        }

        Ok(cfg)
    }

    /// Serializes this configuration into canonical Syncthing `config.xml`.
    ///
    /// # Errors
    /// Returns [`ConfigError::Xml`] if XML writing fails.
    pub fn to_xml(&self) -> Result<String, ConfigError> {
        let mut writer = Writer::new_with_indent(Vec::new(), b' ', 4);
        writer
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;

        let mut root = BytesStart::new("configuration");
        let version_str = self.version.to_string();
        root.push_attribute(("version", version_str.as_str()));
        writer
            .write_event(Event::Start(root))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;

        for folder in &self.folders {
            write_folder(&mut writer, folder)?;
        }
        for device in &self.devices {
            write_device(&mut writer, device)?;
        }
        write_gui(&mut writer, &self.gui)?;
        write_options(&mut writer, &self.options)?;

        writer
            .write_event(Event::End(BytesEnd::new("configuration")))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;

        let mut xml =
            String::from_utf8(writer.into_inner()).map_err(|e| ConfigError::Xml(e.to_string()))?;
        let _ = writeln!(xml);
        Ok(xml)
    }
}

fn tag_name(e: &BytesStart<'_>) -> String {
    e.name().as_ref().to_owned()
}

fn tag_name_end(e: &BytesEnd<'_>) -> String {
    e.name().as_ref().to_owned()
}

fn attr_str(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().flatten().find_map(|attr| {
        if attr.key.as_ref() == key {
            attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(std::borrow::Cow::into_owned)
        } else {
            None
        }
    })
}

fn parse_bool(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

fn parse_folder_attrs(e: &BytesStart<'_>) -> FolderConfig {
    let mut f = FolderConfig::default();
    if let Some(v) = attr_str(e, "id") {
        f.id = v;
    }
    if let Some(v) = attr_str(e, "label") {
        f.label = v;
    }
    if let Some(v) = attr_str(e, "path") {
        f.path = v;
    }
    if let Some(v) = attr_str(e, "type") {
        f.folder_type = FolderType::from_xml(&v);
    }
    if let Some(v) = attr_str(e, "rescanIntervalS") {
        f.rescan_interval_s = v.parse().unwrap_or(f.rescan_interval_s);
    }
    if let Some(v) = attr_str(e, "fsWatcherEnabled") {
        f.fs_watcher_enabled = parse_bool(&v);
    }
    if let Some(v) = attr_str(e, "fsWatcherDelayS") {
        f.fs_watcher_delay_s = v.parse().unwrap_or(f.fs_watcher_delay_s);
    }
    if let Some(v) = attr_str(e, "ignorePerms") {
        f.ignore_perms = parse_bool(&v);
    }
    f
}

fn parse_folder_device_attrs(e: &BytesStart<'_>) -> Result<FolderDeviceConfig, ConfigError> {
    let id_raw = attr_str(e, "id")
        .ok_or_else(|| ConfigError::Xml("missing folder device id attribute".to_owned()))?;
    let id = DeviceId::parse(&id_raw)?;
    Ok(FolderDeviceConfig {
        id,
        encryption_password: String::new(),
        introduced_by: attr_str(e, "introducedBy").unwrap_or_default(),
    })
}

fn parse_device_attrs(e: &BytesStart<'_>) -> Result<DeviceConfig, ConfigError> {
    let id_raw = attr_str(e, "id")
        .ok_or_else(|| ConfigError::Xml("missing device id attribute".to_owned()))?;
    let id = DeviceId::parse(&id_raw)?;
    Ok(DeviceConfig {
        id,
        name: attr_str(e, "name").unwrap_or_default(),
        addresses: Vec::new(),
        compression: attr_str(e, "compression")
            .map(|c| Compression::from_xml(&c))
            .unwrap_or_default(),
        introducer: attr_str(e, "introducer").is_some_and(|v| parse_bool(&v)),
        paused: false,
        untrusted: false,
        auto_accept_folders: false,
        max_send_kbps: 0,
        max_recv_kbps: 0,
        num_connections: 0,
    })
}

fn parse_gui_attrs(e: &BytesStart<'_>, gui: &mut GuiConfig) {
    if let Some(v) = attr_str(e, "enabled") {
        gui.enabled = parse_bool(&v);
    }
    if let Some(v) = attr_str(e, "tls") {
        gui.tls = parse_bool(&v);
    }
}

fn write_text_elem(w: &mut Writer<Vec<u8>>, name: &str, value: &str) -> Result<(), ConfigError> {
    w.write_event(Event::Start(BytesStart::new(name)))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    w.write_event(Event::Text(BytesText::new(value)))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    w.write_event(Event::End(BytesEnd::new(name)))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    Ok(())
}

fn write_folder(w: &mut Writer<Vec<u8>>, f: &FolderConfig) -> Result<(), ConfigError> {
    let mut start = BytesStart::new("folder");
    let rescan = f.rescan_interval_s.to_string();
    let watcher = f.fs_watcher_enabled.to_string();
    let delay = f.fs_watcher_delay_s.to_string();
    let ignore_perms = f.ignore_perms.to_string();
    start.push_attribute(("id", f.id.as_str()));
    start.push_attribute(("label", f.label.as_str()));
    start.push_attribute(("path", f.path.as_str()));
    start.push_attribute(("type", f.folder_type.as_xml()));
    start.push_attribute(("rescanIntervalS", rescan.as_str()));
    start.push_attribute(("fsWatcherEnabled", watcher.as_str()));
    start.push_attribute(("fsWatcherDelayS", delay.as_str()));
    start.push_attribute(("ignorePerms", ignore_perms.as_str()));
    w.write_event(Event::Start(start))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;

    for fd in &f.devices {
        let mut dev = BytesStart::new("device");
        let id = fd.id.to_canonical_string();
        dev.push_attribute(("id", id.as_str()));
        dev.push_attribute(("introducedBy", fd.introduced_by.as_str()));
        w.write_event(Event::Start(dev))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;
        write_text_elem(w, "encryptionPassword", &fd.encryption_password)?;
        w.write_event(Event::End(BytesEnd::new("device")))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;
    }

    let mut ver = BytesStart::new("versioning");
    if !f.versioning.kind.is_empty() {
        ver.push_attribute(("type", f.versioning.kind.as_str()));
    }
    w.write_event(Event::Start(ver))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    for (k, v) in &f.versioning.params {
        let mut param = BytesStart::new("param");
        param.push_attribute(("key", k.as_str()));
        param.push_attribute(("val", v.as_str()));
        w.write_event(Event::Empty(param))
            .map_err(|e| ConfigError::Xml(e.to_string()))?;
    }
    write_text_elem(
        w,
        "cleanupIntervalS",
        &f.versioning.cleanup_interval_s.to_string(),
    )?;
    w.write_event(Event::End(BytesEnd::new("versioning")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;

    write_text_elem(w, "paused", &f.paused.to_string())?;
    write_text_elem(w, "maxConflicts", &f.max_conflicts.to_string())?;
    write_text_elem(w, "markerName", &f.marker_name)?;

    w.write_event(Event::End(BytesEnd::new("folder")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    Ok(())
}

fn write_device(w: &mut Writer<Vec<u8>>, d: &DeviceConfig) -> Result<(), ConfigError> {
    let mut start = BytesStart::new("device");
    let id = d.id.to_canonical_string();
    let introducer = d.introducer.to_string();
    start.push_attribute(("id", id.as_str()));
    start.push_attribute(("name", d.name.as_str()));
    start.push_attribute(("compression", d.compression.as_xml()));
    start.push_attribute(("introducer", introducer.as_str()));
    w.write_event(Event::Start(start))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;

    for addr in &d.addresses {
        write_text_elem(w, "address", addr)?;
    }
    write_text_elem(w, "paused", &d.paused.to_string())?;
    write_text_elem(w, "autoAcceptFolders", &d.auto_accept_folders.to_string())?;
    write_text_elem(w, "maxSendKbps", &d.max_send_kbps.to_string())?;
    write_text_elem(w, "maxRecvKbps", &d.max_recv_kbps.to_string())?;
    write_text_elem(w, "untrusted", &d.untrusted.to_string())?;
    write_text_elem(w, "numConnections", &d.num_connections.to_string())?;

    w.write_event(Event::End(BytesEnd::new("device")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    Ok(())
}

fn write_gui(w: &mut Writer<Vec<u8>>, g: &GuiConfig) -> Result<(), ConfigError> {
    let mut start = BytesStart::new("gui");
    let enabled = g.enabled.to_string();
    let tls = g.tls.to_string();
    start.push_attribute(("enabled", enabled.as_str()));
    start.push_attribute(("tls", tls.as_str()));
    w.write_event(Event::Start(start))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    write_text_elem(w, "address", &g.address)?;
    write_text_elem(w, "apikey", &g.apikey)?;
    write_text_elem(w, "theme", &g.theme)?;
    if !g.user.is_empty() {
        write_text_elem(w, "user", &g.user)?;
    }
    if !g.password.is_empty() {
        write_text_elem(w, "password", &g.password)?;
    }
    w.write_event(Event::End(BytesEnd::new("gui")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    Ok(())
}

fn write_options(w: &mut Writer<Vec<u8>>, o: &OptionsConfig) -> Result<(), ConfigError> {
    w.write_event(Event::Start(BytesStart::new("options")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    for addr in &o.listen_addresses {
        write_text_elem(w, "listenAddress", addr)?;
    }
    for srv in &o.global_announce_servers {
        write_text_elem(w, "globalAnnounceServer", srv)?;
    }
    write_text_elem(
        w,
        "globalAnnounceEnabled",
        &o.global_announce_enabled.to_string(),
    )?;
    write_text_elem(
        w,
        "localAnnounceEnabled",
        &o.local_announce_enabled.to_string(),
    )?;
    write_text_elem(w, "localAnnouncePort", &o.local_announce_port.to_string())?;
    write_text_elem(w, "localAnnounceMCAddr", &o.local_announce_mc_addr)?;
    write_text_elem(w, "maxSendKbps", &o.max_send_kbps.to_string())?;
    write_text_elem(w, "maxRecvKbps", &o.max_recv_kbps.to_string())?;
    write_text_elem(
        w,
        "reconnectionIntervalS",
        &o.reconnection_interval_s.to_string(),
    )?;
    write_text_elem(w, "relaysEnabled", &o.relays_enabled.to_string())?;
    write_text_elem(w, "natEnabled", &o.nat_enabled.to_string())?;
    w.write_event(Event::End(BytesEnd::new("options")))
        .map_err(|e| ConfigError::Xml(e.to_string()))?;
    Ok(())
}
