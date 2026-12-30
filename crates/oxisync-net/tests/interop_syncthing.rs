//! Interop-Gate 1 (`G2`): live mTLS BEP `Hello` + `ClusterConfig` handshake
//! between `oxisync-net` and real Go-Syncthing (`syncthing v1.27.2`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use oxisync_net::{TlsIdentity, connect_tcp};
use oxisync_proto::{BepMessage, Close, ClusterConfig, Hello, MessageCompression, SessionState};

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
async fn interop_gate_1_connects_to_real_go_syncthing() {
    let has_syncthing = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_syncthing {
        return;
    }

    let base = std::env::temp_dir().join(format!("oxisync-g2-interop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let st_home = base.join("syncthing");
    let oxi_home = base.join("oxisync");
    std::fs::create_dir_all(&st_home).unwrap();
    std::fs::create_dir_all(&oxi_home).unwrap();

    // Generate two real Syncthing identities.
    for home in [&st_home, &oxi_home] {
        let status = Command::new("syncthing")
            .args(["generate", "--home"])
            .arg(home)
            .arg("--no-default-folder")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }

    let st_cert = std::fs::read_to_string(st_home.join("cert.pem")).unwrap();
    let st_key = std::fs::read_to_string(st_home.join("key.pem")).unwrap();
    let st_id = TlsIdentity::from_pem(&st_cert, &st_key).unwrap().device_id;

    let oxi_cert = std::fs::read_to_string(oxi_home.join("cert.pem")).unwrap();
    let oxi_key = std::fs::read_to_string(oxi_home.join("key.pem")).unwrap();
    let oxi_id = TlsIdentity::from_pem(&oxi_cert, &oxi_key).unwrap();

    let bep_port = free_port();
    let gui_port = free_port();
    let cfg_xml = format!(
        r#"<configuration version="37">
    <device id="{st_id}" name="go-st" compression="metadata" introducer="false"/>
    <device id="{oxi_peer}" name="oxisync" compression="metadata" introducer="false">
        <address>dynamic</address>
    </device>
    <gui enabled="true" tls="false">
        <address>127.0.0.1:{gui_port}</address>
        <apikey>oxisync-interop-test-key</apikey>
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
        oxi_peer = oxi_id.device_id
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

    // Retry briefly until Go-Syncthing starts listening.
    let mut connected = None;
    for _ in 0..40 {
        if let Ok(conn) = connect_tcp(target, st_id, &oxi_id).await {
            connected = Some(conn);
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let mut conn = connected.expect("failed to establish mTLS BEP connection to Go-Syncthing");

    conn.send_hello(&Hello {
        device_name: "oxisync-g2".to_owned(),
        client_name: "oxisync".to_owned(),
        client_version: "v0.1.0".to_owned(),
    })
    .await
    .unwrap();

    let peer_hello = tokio::time::timeout(Duration::from_secs(5), conn.recv_hello())
        .await
        .expect("timed out waiting for Go-Syncthing Hello")
        .unwrap();
    assert_eq!(peer_hello.client_name, "syncthing");

    conn.send_message(
        &BepMessage::ClusterConfig(ClusterConfig::default()),
        MessageCompression::None,
    )
    .await
    .unwrap();

    let first_msg = tokio::time::timeout(Duration::from_secs(5), conn.recv_message())
        .await
        .expect("timed out waiting for Go-Syncthing ClusterConfig")
        .unwrap();
    assert!(matches!(first_msg, BepMessage::ClusterConfig(_)));
    assert!(matches!(
        conn.session().state(),
        SessionState::Active { .. }
    ));

    conn.send_message(&BepMessage::Ping, MessageCompression::None)
        .await
        .unwrap();
    conn.send_message(
        &BepMessage::Close(Close {
            reason: "interop gate 1 ok".to_owned(),
        }),
        MessageCompression::None,
    )
    .await
    .unwrap();

    drop(_guard);
    let _ = std::fs::remove_dir_all(&base);
}
