//! Loopback mTLS BEP and Relay v1 tests for `oxisync-net`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;

use oxisync_net::{
    BepTcpListener, RELAY_MAGIC, RelayMessage, TlsIdentity, connect_tcp, decode_relay_message,
    encode_relay_message,
};
use oxisync_proto::{BepMessage, Close, ClusterConfig, Hello, MessageCompression, SessionState};

fn generate_syncthing_identity(dir: &Path) -> Option<TlsIdentity> {
    let ok = Command::new("syncthing")
        .args(["generate", "--home"])
        .arg(dir)
        .arg("--no-default-folder")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        return None;
    }
    let cert = std::fs::read_to_string(dir.join("cert.pem")).unwrap();
    let key = std::fs::read_to_string(dir.join("key.pem")).unwrap();
    Some(TlsIdentity::from_pem(&cert, &key).unwrap())
}

#[test]
fn relay_v1_messages_roundtrip() {
    let msgs = vec![
        RelayMessage::Ping,
        RelayMessage::Pong,
        RelayMessage::JoinRelayRequest,
        RelayMessage::JoinSessionRequest {
            key: vec![1, 2, 3, 4, 5],
        },
        RelayMessage::Response {
            code: 0,
            message: "success".to_owned(),
        },
        RelayMessage::ConnectRequest { id: vec![0xAA; 32] },
        RelayMessage::SessionInvitation {
            from: vec![0xBB; 32],
            key: vec![7, 8, 9],
            address: vec![127, 0, 0, 1],
            port: 22067,
            server_socket: true,
        },
    ];
    for msg in msgs {
        let enc = encode_relay_message(&msg);
        assert_eq!(&enc[..4], &RELAY_MAGIC.to_be_bytes());
        assert_eq!(decode_relay_message(&enc[..enc.len() - 1]).unwrap(), None);
        let (dec, consumed) = decode_relay_message(&enc).unwrap().unwrap();
        assert_eq!(consumed, enc.len());
        assert_eq!(dec, msg);
    }

    let mut bad = encode_relay_message(&RelayMessage::Ping);
    bad[0] ^= 0xFF;
    assert!(decode_relay_message(&bad).is_err());
}

#[tokio::test]
async fn loopback_mtls_bep_exchange_and_wrong_id_rejection() {
    let base = std::env::temp_dir().join(format!("oxisync-net-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir_a = base.join("a");
    let dir_b = base.join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let (Some(id_a), Some(id_b)) = (
        generate_syncthing_identity(&dir_a),
        generate_syncthing_identity(&dir_b),
    ) else {
        let _ = std::fs::remove_dir_all(&base);
        return;
    };

    let bind: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = BepTcpListener::bind(bind, &id_a, Some(vec![id_b.device_id]))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (peer, mut conn) = listener.accept().await.unwrap();
        let hello = conn.recv_hello().await.unwrap();
        conn.send_hello(&Hello {
            device_name: "server".to_owned(),
            client_name: "oxisync".to_owned(),
            client_version: "v0.1.0".to_owned(),
        })
        .await
        .unwrap();
        let _cc = conn.recv_message().await.unwrap();
        conn.send_message(
            &BepMessage::ClusterConfig(ClusterConfig::default()),
            MessageCompression::Lz4,
        )
        .await
        .unwrap();
        let ping = conn.recv_message().await.unwrap();
        assert_eq!(ping, BepMessage::Ping);
        let close = conn.recv_message().await.unwrap();
        assert!(matches!(close, BepMessage::Close(_)));
        (peer, hello)
    });

    let mut client = connect_tcp(addr, id_a.device_id, &id_b).await.unwrap();
    client
        .send_hello(&Hello {
            device_name: "client".to_owned(),
            client_name: "oxisync".to_owned(),
            client_version: "v0.1.0".to_owned(),
        })
        .await
        .unwrap();
    let server_hello = client.recv_hello().await.unwrap();
    assert_eq!(server_hello.device_name, "server");
    client
        .send_message(
            &BepMessage::ClusterConfig(ClusterConfig::default()),
            MessageCompression::None,
        )
        .await
        .unwrap();
    let _cc = client.recv_message().await.unwrap();
    assert!(matches!(
        client.session().state(),
        SessionState::Active { .. }
    ));
    client
        .send_message(&BepMessage::Ping, MessageCompression::None)
        .await
        .unwrap();
    client
        .send_message(
            &BepMessage::Close(Close {
                reason: "done".to_owned(),
            }),
            MessageCompression::None,
        )
        .await
        .unwrap();

    let (seen_peer, seen_hello) = server_task.await.unwrap();
    assert_eq!(seen_peer, id_b.device_id);
    assert_eq!(seen_hello.device_name, "client");

    // Wrong expected peer ID must fail the TLS handshake.
    let err = connect_tcp(addr, id_b.device_id, &id_b).await;
    assert!(err.is_err());

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn nat_codecs_and_connection_roles() {
    use oxisync_net::{
        ConnectionRole, STUN_MAGIC_COOKIE, decode_natpmp_external_ip_response,
        decode_stun_xor_mapped_ipv4, encode_natpmp_external_ip_request, encode_natpmp_map_request,
        encode_pcp_map_request, encode_stun_binding_request,
    };
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    assert!(!ConnectionRole::PrimaryMetadata.is_secondary());
    assert!(ConnectionRole::SecondaryData.is_secondary());

    assert_eq!(encode_natpmp_external_ip_request(), [0, 0]);
    let map = encode_natpmp_map_request(true, 22000, 22000, 3600);
    assert_eq!(map[1], 2);
    let ip_resp = [0, 128, 0, 0, 0, 0, 0, 1, 203, 0, 113, 42];
    assert_eq!(
        decode_natpmp_external_ip_response(&ip_resp).unwrap(),
        Ipv4Addr::new(203, 0, 113, 42)
    );

    let pcp = encode_pcp_map_request(Ipv6Addr::LOCALHOST, [7; 12], 6, 22000, 22000, 3600);
    assert_eq!(pcp[0], 2);
    assert_eq!(pcp[1], 1);

    let stun_req = encode_stun_binding_request([9; 12]);
    assert_eq!(&stun_req[4..8], &STUN_MAGIC_COOKIE.to_be_bytes());
    let mut stun_resp = vec![0x01, 0x01, 0x00, 0x0C];
    stun_resp.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    stun_resp.extend_from_slice(&[9; 12]);
    stun_resp.extend_from_slice(&[0x00, 0x20, 0x00, 0x08, 0x00, 0x01]);
    let xport = 22000u16 ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
    stun_resp.extend_from_slice(&xport.to_be_bytes());
    let c = STUN_MAGIC_COOKIE.to_be_bytes();
    stun_resp.extend_from_slice(&[203 ^ c[0], c[1], 113 ^ c[2], 7 ^ c[3]]);
    assert_eq!(
        decode_stun_xor_mapped_ipv4(&stun_resp).unwrap(),
        (IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)), 22000)
    );
}

#[tokio::test]
async fn generated_self_signed_identities_complete_mtls_bep_handshake() {
    let (_ca, _ka, id_a) = TlsIdentity::generate_self_signed("syncthing").unwrap();
    let (_cb, _kb, id_b) = TlsIdentity::generate_self_signed("syncthing").unwrap();
    assert_ne!(id_a.device_id, id_b.device_id);

    let bind: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = BepTcpListener::bind(bind, &id_a, Some(vec![id_b.device_id]))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (peer, mut conn) = listener.accept().await.unwrap();
        let hello = conn.recv_hello().await.unwrap();
        conn.send_hello(&Hello {
            device_name: "gen-server".to_owned(),
            client_name: "oxisync".to_owned(),
            client_version: "v0.1.0".to_owned(),
        })
        .await
        .unwrap();
        (peer, hello)
    });

    let mut client = connect_tcp(addr, id_a.device_id, &id_b).await.unwrap();
    client
        .send_hello(&Hello {
            device_name: "gen-client".to_owned(),
            client_name: "oxisync".to_owned(),
            client_version: "v0.1.0".to_owned(),
        })
        .await
        .unwrap();
    let s_hello = client.recv_hello().await.unwrap();
    assert_eq!(s_hello.device_name, "gen-server");

    let (seen_peer, c_hello) = server_task.await.unwrap();
    assert_eq!(seen_peer, id_b.device_id);
    assert_eq!(c_hello.device_name, "gen-client");
}

#[test]
fn load_or_generate_persists_identity_and_matches_syncthing_cli() {
    let base = std::env::temp_dir().join(format!("oxisync-certgen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let cert_path = base.join("cert.pem");
    let key_path = base.join("key.pem");

    let first = TlsIdentity::load_or_generate(&cert_path, &key_path).unwrap();
    let second = TlsIdentity::load_or_generate(&cert_path, &key_path).unwrap();
    assert_eq!(first.device_id, second.device_id);

    if let Ok(out) = Command::new("syncthing")
        .args(["--home"])
        .arg(&base)
        .arg("--device-id")
        .output()
        && out.status.success()
    {
        let go_id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        assert_eq!(go_id, first.device_id.to_canonical_string());
    }

    let _ = std::fs::remove_dir_all(&base);
}
