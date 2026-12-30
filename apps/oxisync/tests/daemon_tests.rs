//! End-to-end tests for the live `oxisync serve` daemon.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use oxisync_config::{
    Compression, Config, DeviceConfig, FolderConfig, FolderDeviceConfig, GuiConfig, OptionsConfig,
};
use oxisync_identity::DeviceId;

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn oxisync_bin() -> &'static str {
    env!("CARGO_BIN_EXE_oxisync")
}

fn http_get_local(port: u16, path: &str) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn wait_for_health(port: u16, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(resp) = http_get_local(port, "/rest/noauth/health")
            && resp.contains("\"OK\"")
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("oxisync serve on port {port} did not become healthy in {timeout:?}");
}

fn make_device_cfg(id: DeviceId, name: &str, addr: String) -> DeviceConfig {
    DeviceConfig {
        id,
        name: name.to_owned(),
        addresses: vec![addr],
        compression: Compression::Metadata,
        introducer: false,
        paused: false,
        untrusted: false,
        auto_accept_folders: false,
        max_send_kbps: 0,
        max_recv_kbps: 0,
        num_connections: 0,
    }
}

fn bootstrap_node_id(home: &Path) -> DeviceId {
    let cert = home.join("cert.pem");
    let key = home.join("key.pem");
    let _ = oxisync_net::TlsIdentity::load_or_generate(&cert, &key).unwrap();
    let pem = std::fs::read_to_string(&cert).unwrap();
    DeviceId::from_cert_pem(&pem).unwrap()
}

#[test]
fn serve_daemon_syncs_files_between_two_oxisync_nodes() {
    let base = std::env::temp_dir().join(format!("oxisync-daemon-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home_a = base.join("a-home");
    let home_b = base.join("b-home");
    let dir_a = base.join("a-data");
    let dir_b = base.join("b-data");
    std::fs::create_dir_all(dir_a.join(".stfolder")).unwrap();
    std::fs::create_dir_all(dir_b.join(".stfolder")).unwrap();
    std::fs::write(dir_a.join("hello.txt"), b"hello live oxisync daemon").unwrap();

    let id_a = bootstrap_node_id(&home_a);
    let id_b = bootstrap_node_id(&home_b);
    let gui_a = free_port();
    let gui_b = free_port();
    let bep_a = free_port();
    let bep_b = free_port();

    let make_cfg = |gui_port: u16, peer_id: DeviceId, peer_bep: u16, data: &Path| {
        let cfg = Config {
            folders: vec![FolderConfig {
                id: "shared".to_owned(),
                label: "Shared".to_owned(),
                path: data.display().to_string(),
                rescan_interval_s: 2,
                devices: vec![FolderDeviceConfig {
                    id: peer_id,
                    encryption_password: String::new(),
                    introduced_by: String::new(),
                }],
                ..FolderConfig::default()
            }],
            devices: vec![make_device_cfg(
                peer_id,
                "peer",
                format!("tcp://127.0.0.1:{peer_bep}"),
            )],
            gui: GuiConfig {
                address: format!("127.0.0.1:{gui_port}"),
                apikey: String::new(),
                ..GuiConfig::default()
            },
            options: OptionsConfig {
                local_announce_enabled: false,
                global_announce_enabled: false,
                relays_enabled: false,
                nat_enabled: false,
                ..OptionsConfig::default()
            },
            ..Config::default()
        };
        cfg.to_xml().unwrap()
    };

    std::fs::write(
        home_a.join("config.xml"),
        make_cfg(gui_a, id_b, bep_b, &dir_a),
    )
    .unwrap();
    std::fs::write(
        home_b.join("config.xml"),
        make_cfg(gui_b, id_a, bep_a, &dir_b),
    )
    .unwrap();

    let _node_a = KillOnDrop(
        Command::new(oxisync_bin())
            .args([
                "serve",
                "--home",
                &home_a.display().to_string(),
                "--gui-addr",
                &format!("127.0.0.1:{gui_a}"),
                "--bep-addr",
                &format!("127.0.0.1:{bep_a}"),
                "--no-discovery",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let _node_b = KillOnDrop(
        Command::new(oxisync_bin())
            .args([
                "serve",
                "--home",
                &home_b.display().to_string(),
                "--gui-addr",
                &format!("127.0.0.1:{gui_b}"),
                "--bep-addr",
                &format!("127.0.0.1:{bep_b}"),
                "--no-discovery",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    wait_for_health(gui_a, Duration::from_secs(10));
    wait_for_health(gui_b, Duration::from_secs(10));

    let target = dir_b.join("hello.txt");
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(bytes) = std::fs::read(&target)
            && bytes == b"hello live oxisync daemon"
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(
        std::fs::read(&target).expect("hello.txt should sync to node B"),
        b"hello live oxisync daemon"
    );

    let status_b = http_get_local(gui_b, "/rest/system/status").unwrap();
    assert!(status_b.contains(&id_b.to_canonical_string()));
    let db_b = http_get_local(gui_b, "/rest/db/status?folder=shared").unwrap();
    assert!(db_b.contains("\"localFiles\":1"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn serve_daemon_syncs_with_live_go_syncthing_if_installed() {
    let has_syncthing = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_syncthing {
        return;
    }

    let base = std::env::temp_dir().join(format!("oxisync-daemon-go-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let st_home = base.join("st-home");
    let oxi_home = base.join("oxi-home");
    let st_dir = base.join("st-data");
    let oxi_dir = base.join("oxi-data");
    std::fs::create_dir_all(&st_home).unwrap();
    std::fs::create_dir_all(st_dir.join(".stfolder")).unwrap();
    std::fs::create_dir_all(oxi_dir.join(".stfolder")).unwrap();
    let payload = b"from live go-syncthing to live oxisync serve daemon";
    std::fs::write(st_dir.join("from-go-daemon.txt"), payload).unwrap();

    assert!(
        Command::new("syncthing")
            .args(["generate", "--home"])
            .arg(&st_home)
            .arg("--no-default-folder")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    let st_id =
        DeviceId::from_cert_pem(&std::fs::read_to_string(st_home.join("cert.pem")).unwrap())
            .unwrap();
    let oxi_id = bootstrap_node_id(&oxi_home);

    let st_bep = free_port();
    let st_gui = free_port();
    let oxi_bep = free_port();
    let oxi_gui = free_port();

    let st_cfg = format!(
        r#"<configuration version="37">
    <folder id="daemon-go" label="Go" path="{st_path}" type="sendreceive" rescanIntervalS="60" fsWatcherEnabled="true" fsWatcherDelayS="1" ignorePerms="true">
        <device id="{st_id}" introducedBy=""/>
        <device id="{oxi_id}" introducedBy=""/>
        <markerName>.stfolder</markerName>
    </folder>
    <device id="{st_id}" name="go-st" compression="metadata" introducer="false"/>
    <device id="{oxi_id}" name="oxisync" compression="never" introducer="false">
        <address>dynamic</address>
    </device>
    <gui enabled="true" tls="false">
        <address>127.0.0.1:{st_gui}</address>
        <apikey>oxisync-daemon-go-key</apikey>
    </gui>
    <options>
        <listenAddress>tcp://127.0.0.1:{st_bep}</listenAddress>
        <globalAnnounceEnabled>false</globalAnnounceEnabled>
        <localAnnounceEnabled>false</localAnnounceEnabled>
        <relaysEnabled>false</relaysEnabled>
        <natEnabled>false</natEnabled>
        <startBrowser>false</startBrowser>
    </options>
</configuration>"#,
        st_path = st_dir.display(),
        st_id = st_id.to_canonical_string(),
        oxi_id = oxi_id.to_canonical_string(),
    );
    std::fs::write(st_home.join("config.xml"), st_cfg).unwrap();

    let oxi_cfg = Config {
        folders: vec![FolderConfig {
            id: "daemon-go".to_owned(),
            label: "Go".to_owned(),
            path: oxi_dir.display().to_string(),
            rescan_interval_s: 2,
            devices: vec![FolderDeviceConfig {
                id: st_id,
                encryption_password: String::new(),
                introduced_by: String::new(),
            }],
            ..FolderConfig::default()
        }],
        devices: vec![make_device_cfg(
            st_id,
            "go-st",
            format!("tcp://127.0.0.1:{st_bep}"),
        )],
        gui: GuiConfig {
            address: format!("127.0.0.1:{oxi_gui}"),
            apikey: String::new(),
            ..GuiConfig::default()
        },
        options: OptionsConfig {
            local_announce_enabled: false,
            global_announce_enabled: false,
            relays_enabled: false,
            nat_enabled: false,
            ..OptionsConfig::default()
        },
        ..Config::default()
    };
    std::fs::write(oxi_home.join("config.xml"), oxi_cfg.to_xml().unwrap()).unwrap();

    let _go = KillOnDrop(
        Command::new("syncthing")
            .args(["serve", "--home"])
            .arg(&st_home)
            .arg("--no-browser")
            .arg("--no-restart")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let _oxi = KillOnDrop(
        Command::new(oxisync_bin())
            .args([
                "serve",
                "--home",
                &oxi_home.display().to_string(),
                "--gui-addr",
                &format!("127.0.0.1:{oxi_gui}"),
                "--bep-addr",
                &format!("127.0.0.1:{oxi_bep}"),
                "--no-discovery",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    wait_for_health(oxi_gui, Duration::from_secs(10));

    let target = oxi_dir.join("from-go-daemon.txt");
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        if let Ok(bytes) = std::fs::read(&target)
            && bytes == payload
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    assert_eq!(
        std::fs::read(&target).expect("file should sync from Go-Syncthing to oxisync serve"),
        payload
    );

    let _ = std::fs::remove_dir_all(&base);
}
