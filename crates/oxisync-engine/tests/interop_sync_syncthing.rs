//! Interop-Gate 2 (`G3`): real bidirectional folder sync between `oxisync-engine`
//! and live Go-Syncthing (`syncthing v1.27.2`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use oxisync_config::IgnoreMatcher;
use oxisync_db::MetadataStore;
use oxisync_engine::{handle_block_request, pull_file_blocks, scan_with_versions, short_device_id};
use oxisync_net::{TlsIdentity, connect_tcp};
use oxisync_proto::{
    BepMessage, Close, ClusterConfig, Compression, Device, Folder, Hello, Index, MessageCompression,
};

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

#[tokio::test]
async fn interop_gate_2_bidirectional_sync_with_go_syncthing() {
    let has_syncthing = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_syncthing {
        return;
    }

    let base = std::env::temp_dir().join(format!("oxisync-g3-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let st_home = base.join("st_home");
    let oxi_home = base.join("oxi_home");
    let st_folder = base.join("st_data");
    let oxi_folder = base.join("oxi_data");
    for d in [&st_home, &oxi_home, &st_folder, &oxi_folder] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::create_dir_all(st_folder.join(".stfolder")).unwrap();
    std::fs::create_dir_all(st_folder.join("sub")).unwrap();
    std::fs::create_dir_all(oxi_folder.join(".stfolder")).unwrap();

    // Seed Go-Syncthing folder with a multi-KiB file and a nested binary file.
    let from_go_content: Vec<u8> = (0..8192u32).map(|i| (i % 251) as u8).collect();
    let nested_content = b"nested file synced from Go-Syncthing to OxiSync!";
    std::fs::write(st_folder.join("from-go.txt"), &from_go_content).unwrap();
    std::fs::write(st_folder.join("sub/data.bin"), nested_content).unwrap();

    // Seed OxiSync folder with a file to push to Go-Syncthing.
    let from_oxi_content = b"Hello Go-Syncthing, sent from pure Rust OxiSync!";
    std::fs::write(oxi_folder.join("from-oxisync.txt"), from_oxi_content).unwrap();

    for home in [&st_home, &oxi_home] {
        assert!(
            Command::new("syncthing")
                .args(["generate", "--home"])
                .arg(home)
                .arg("--no-default-folder")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }

    let st_id = TlsIdentity::from_pem(
        &std::fs::read_to_string(st_home.join("cert.pem")).unwrap(),
        &std::fs::read_to_string(st_home.join("key.pem")).unwrap(),
    )
    .unwrap()
    .device_id;
    let oxi_id = TlsIdentity::from_pem(
        &std::fs::read_to_string(oxi_home.join("cert.pem")).unwrap(),
        &std::fs::read_to_string(oxi_home.join("key.pem")).unwrap(),
    )
    .unwrap();

    let bep_port = free_port();
    let gui_port = free_port();
    let cfg_xml = format!(
        r#"<configuration version="37">
    <folder id="g3-test" label="G3" path="{st_path}" type="sendreceive" rescanIntervalS="60" fsWatcherEnabled="true" fsWatcherDelayS="1" ignorePerms="true">
        <device id="{st_id}" introducedBy=""/>
        <device id="{oxi_peer}" introducedBy=""/>
        <markerName>.stfolder</markerName>
    </folder>
    <device id="{st_id}" name="go-st" compression="metadata" introducer="false"/>
    <device id="{oxi_peer}" name="oxisync" compression="never" introducer="false">
        <address>dynamic</address>
    </device>
    <gui enabled="true" tls="false">
        <address>127.0.0.1:{gui_port}</address>
        <apikey>oxisync-g3-key</apikey>
    </gui>
    <options>
        <listenAddress>tcp://127.0.0.1:{bep_port}</listenAddress>
        <globalAnnounceEnabled>false</globalAnnounceEnabled>
        <localAnnounceEnabled>false</localAnnounceEnabled>
        <relaysEnabled>false</relaysEnabled>
        <natEnabled>false</natEnabled>
        <startBrowser>false</startBrowser>
        <autoUpgradeIntervalH>0</autoUpgradeIntervalH>
        <crashReportingEnabled>false</crashReportingEnabled>
    </options>
</configuration>"#,
        st_path = st_folder.display(),
        oxi_peer = oxi_id.device_id,
    );
    std::fs::write(st_home.join("config.xml"), cfg_xml).unwrap();

    let child = Command::new("syncthing")
        .args(["serve", "--home"])
        .arg(&st_home)
        .args(["--no-browser", "--no-restart", "--no-upgrade"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = KillOnDrop(child);

    let target: SocketAddr = format!("127.0.0.1:{bep_port}").parse().unwrap();
    let mut connected = None;
    for _ in 0..40 {
        if let Ok(conn) = connect_tcp(target, st_id, &oxi_id).await {
            connected = Some(conn);
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let mut conn = connected.expect("failed to connect to Go-Syncthing");

    conn.send_hello(&Hello {
        device_name: "oxisync-g3".to_owned(),
        client_name: "oxisync".to_owned(),
        client_version: "v0.1.0".to_owned(),
    })
    .await
    .unwrap();
    let _peer_hello = tokio::time::timeout(Duration::from_secs(5), conn.recv_hello())
        .await
        .unwrap()
        .unwrap();

    let cc = ClusterConfig {
        folders: vec![Folder {
            id: "g3-test".to_owned(),
            label: "G3".to_owned(),
            ignore_permissions: true,
            devices: vec![
                Device {
                    id: st_id.as_bytes().to_vec(),
                    name: "go-st".to_owned(),
                    compression: Compression::Never,
                    index_id: 0x0102_0304_0506_0708,
                    ..Device::default()
                },
                Device {
                    id: oxi_id.device_id.as_bytes().to_vec(),
                    name: "oxisync".to_owned(),
                    compression: Compression::Never,
                    index_id: 0x1112_1314_1516_1718,
                    ..Device::default()
                },
            ],
            ..Folder::default()
        }],
        secondary: false,
    };
    conn.send_message(&BepMessage::ClusterConfig(cc), MessageCompression::None)
        .await
        .unwrap();
    let _peer_cc = tokio::time::timeout(Duration::from_secs(5), conn.recv_message())
        .await
        .unwrap()
        .unwrap();

    // Advertise OxiSync's local file to Go-Syncthing.
    let ignores = IgnoreMatcher::default();
    let local_files = scan_with_versions(
        &oxi_folder,
        ".stfolder",
        &ignores,
        short_device_id(oxi_id.device_id.as_bytes()),
        0,
    )
    .unwrap();
    conn.send_message(
        &BepMessage::Index(Index {
            folder: "g3-test".to_owned(),
            files: local_files,
        }),
        MessageCompression::None,
    )
    .await
    .unwrap();

    let mut store = MetadataStore::open_in_memory().unwrap();
    let mut remote_files = Vec::new();
    let mut req_id = 1i32;
    let mut served = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);

    // Loop: receive Go-Syncthing Index (pulling files), serve Go-Syncthing Requests.
    while tokio::time::Instant::now() < deadline {
        let pulled_ok =
            oxi_folder.join("from-go.txt").exists() && oxi_folder.join("sub/data.bin").exists();
        let pushed_ok = st_folder.join("from-oxisync.txt").exists();
        if pulled_ok && pushed_ok {
            break;
        }
        let Ok(Ok(msg)) =
            tokio::time::timeout(Duration::from_millis(500), conn.recv_message()).await
        else {
            continue;
        };
        match msg {
            BepMessage::Index(idx) | BepMessage::IndexUpdate(idx) if idx.folder == "g3-test" => {
                store
                    .upsert_batch("g3-test", st_id, &idx.files, 1000)
                    .unwrap();
                for fi in idx.files {
                    if fi.deleted || fi.invalid || fi.name == "from-oxisync.txt" {
                        continue;
                    }
                    if fi.file_type == oxisync_proto::FileInfoType::Directory {
                        std::fs::create_dir_all(oxi_folder.join(&fi.name)).unwrap();
                    } else if fi.file_type == oxisync_proto::FileInfoType::File {
                        pull_file_blocks(
                            &mut conn,
                            "g3-test",
                            &oxi_folder,
                            &fi,
                            &mut req_id,
                            &mut served,
                        )
                        .await
                        .unwrap();
                    }
                    remote_files.push(fi);
                }
            }
            BepMessage::Request(req) => {
                let resp = handle_block_request(&oxi_folder, &req);
                served += 1;
                conn.send_message(&BepMessage::Response(resp), MessageCompression::None)
                    .await
                    .unwrap();
            }
            BepMessage::Ping | BepMessage::DownloadProgress(_) => {}
            BepMessage::Close(_) => break,
            _ => {}
        }
    }

    let _ = conn
        .send_message(
            &BepMessage::Close(Close {
                reason: "g3 done".to_owned(),
            }),
            MessageCompression::None,
        )
        .await;

    // Verify Go -> OxiSync byte-exact.
    assert_eq!(
        std::fs::read(oxi_folder.join("from-go.txt")).expect("from-go.txt not pulled"),
        from_go_content
    );
    assert_eq!(
        std::fs::read(oxi_folder.join("sub/data.bin")).expect("sub/data.bin not pulled"),
        nested_content
    );
    // Verify OxiSync -> Go byte-exact.
    assert_eq!(
        std::fs::read(st_folder.join("from-oxisync.txt")).expect("from-oxisync.txt not pushed"),
        from_oxi_content
    );
    assert!(served >= 1);

    drop(_guard);
    let _ = std::fs::remove_dir_all(&base);
}
