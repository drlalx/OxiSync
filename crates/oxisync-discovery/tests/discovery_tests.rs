//! Unit and loopback UDP tests for `oxisync-discovery`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use oxisync_discovery::{
    Announce, DEFAULT_GLOBAL_DISCOVERY_URL, DiscoveryCache, LOCAL_DISCOVERY_MAGIC,
    build_lookup_url, decode_announce, decode_lookup_json, encode_announce, encode_announce_json,
    recv_announce, send_announce,
};
use oxisync_identity::DeviceId;
use tokio::net::UdpSocket;

#[test]
fn announce_roundtrip_and_magic_validation() {
    let ann = Announce {
        id: DeviceId::from_bytes([0x42; 32]),
        addresses: vec![
            "tcp://0.0.0.0:22000".to_owned(),
            "quic://0.0.0.0:22000".to_owned(),
        ],
        instance_id: 987_654_321,
    };
    let bytes = encode_announce(&ann);
    assert_eq!(&bytes[..4], &LOCAL_DISCOVERY_MAGIC.to_be_bytes());
    let decoded = decode_announce(&bytes).unwrap();
    assert_eq!(decoded, ann);

    let mut bad = bytes;
    bad[0] ^= 0xFF;
    assert!(decode_announce(&bad).is_err());
}

#[test]
fn discovery_cache_tracks_ttl_and_restart() {
    let mut cache = DiscoveryCache::new(1000);
    let id = DeviceId::from_bytes([1; 32]);
    let ann1 = Announce {
        id,
        addresses: vec!["tcp://10.0.0.1:22000".to_owned()],
        instance_id: 1,
    };
    assert!(!cache.record(&ann1, 100));
    assert_eq!(cache.lookup(&id, 500), &["tcp://10.0.0.1:22000"]);

    let ann2 = Announce {
        id,
        addresses: vec!["tcp://10.0.0.2:22000".to_owned()],
        instance_id: 2,
    };
    assert!(cache.record(&ann2, 600));
    assert_eq!(cache.lookup(&id, 1500), &["tcp://10.0.0.2:22000"]);
    assert!(cache.lookup(&id, 1700).is_empty());
    cache.prune_expired(1700);
    assert!(cache.is_empty());
}

#[tokio::test]
async fn loopback_udp_announce_exchange() {
    let rx = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let tx = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let target = rx.local_addr().unwrap();

    let ann = Announce {
        id: DeviceId::from_bytes([0x77; 32]),
        addresses: vec!["tcp://127.0.0.1:22000".to_owned()],
        instance_id: 55,
    };
    send_announce(&tx, target, &ann).await.unwrap();
    let (_src, received) = recv_announce(&rx).await.unwrap();
    assert_eq!(received, ann);
}

#[test]
fn global_discovery_url_and_json_roundtrip() {
    let id = DeviceId::from_bytes([0x11; 32]);
    let url = build_lookup_url(DEFAULT_GLOBAL_DISCOVERY_URL, id).unwrap();
    assert!(url.starts_with("https://discovery.syncthing.net/v2/?device="));
    assert!(build_lookup_url("ftp://bad", id).is_err());

    let addrs = vec![
        "tcp://203.0.113.5:22000".to_owned(),
        "relay://198.51.100.1:22067/?id=ABC".to_owned(),
    ];
    let json = encode_announce_json(&addrs);
    let parsed = decode_lookup_json(&json).unwrap();
    assert_eq!(parsed, addrs);
    assert!(decode_lookup_json("{}").is_err());
}
