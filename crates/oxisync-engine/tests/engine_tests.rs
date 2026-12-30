//! Unit and loopback sync tests for `oxisync-engine`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::SocketAddr;
use std::process::Command;

use oxisync_config::{FolderType, IgnoreMatcher};
use oxisync_db::MetadataStore;
use oxisync_engine::{
    RateLimiter, SyncAction, VersionOrdering, Winner, compare_vectors, increment_vector,
    merge_vectors, plan_folder_sync, scan_with_versions, select_global_winner, short_device_id,
    sync_folder_with_peer,
};
use oxisync_net::{BepTcpListener, TlsIdentity, connect_tcp};
use oxisync_proto::{
    BepMessage, Close, ClusterConfig, Counter, Device, FileInfo, Folder, Hello, MessageCompression,
    Vector,
};

fn vec_of(pairs: &[(u64, u64)]) -> Vector {
    Vector {
        counters: pairs
            .iter()
            .map(|&(id, value)| Counter { id, value })
            .collect(),
    }
}

#[test]
fn vector_clocks_compare_merge_and_break_ties() {
    let a = vec_of(&[(1, 2), (2, 1)]);
    let b = vec_of(&[(1, 2), (2, 2)]);
    let c = vec_of(&[(1, 3), (2, 1)]);

    assert_eq!(compare_vectors(&a, &a), VersionOrdering::Equal);
    assert_eq!(compare_vectors(&a, &b), VersionOrdering::Lesser);
    assert_eq!(compare_vectors(&b, &a), VersionOrdering::Greater);
    assert_eq!(compare_vectors(&b, &c), VersionOrdering::Concurrent);
    assert_eq!(merge_vectors(&b, &c), vec_of(&[(1, 3), (2, 2)]));
    assert_eq!(increment_vector(&a, 1), vec_of(&[(1, 3), (2, 1)]));

    let f_old = FileInfo {
        name: "x.txt".to_owned(),
        version: b,
        modified_s: 100,
        ..FileInfo::default()
    };
    let f_new = FileInfo {
        name: "x.txt".to_owned(),
        version: c,
        modified_s: 200,
        ..FileInfo::default()
    };
    assert_eq!(select_global_winner(&f_old, &f_new), Winner::RightConflict);
}

#[test]
fn planner_respects_send_only_and_detects_conflicts() {
    let remote = vec![
        FileInfo {
            name: "new.txt".to_owned(),
            version: vec_of(&[(2, 1)]),
            ..FileInfo::default()
        },
        FileInfo {
            name: "both.txt".to_owned(),
            version: vec_of(&[(2, 1)]),
            modified_s: 500,
            ..FileInfo::default()
        },
    ];
    let local = vec![FileInfo {
        name: "both.txt".to_owned(),
        version: vec_of(&[(1, 1)]),
        modified_s: 100,
        ..FileInfo::default()
    }];

    let send_only = plan_folder_sync(&local, &remote, FolderType::SendOnly);
    assert!(matches!(send_only[0], SyncAction::KeepLocal { .. }));

    let sr = plan_folder_sync(&local, &remote, FolderType::SendReceive);
    assert!(matches!(sr[0], SyncAction::PullFile { .. }));
    assert!(matches!(sr[1], SyncAction::ResolveConflict { .. }));
}

#[test]
fn rate_limiter_throttles_after_burst() {
    let mut rl = RateLimiter::new(10, 0); // 10 KiB/s, burst 16 KiB
    assert_eq!(rl.consume(16 * 1024, 0), 0);
    assert!(rl.consume(10 * 1024, 0) >= 999);
    assert_eq!(rl.consume(1024, 5000), 0);

    let mut unlimited = RateLimiter::new(0, 0);
    assert_eq!(unlimited.consume(100_000_000, 0), 0);
}

#[tokio::test]
async fn loopback_oxisync_to_oxisync_folder_sync() {
    let has_st = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_st {
        return;
    }

    let base = std::env::temp_dir().join(format!("oxisync-eng-loop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (home_a, home_b) = (base.join("a_home"), base.join("b_home"));
    let (dir_a, dir_b) = (base.join("a_data"), base.join("b_data"));
    for d in [&home_a, &home_b, &dir_a, &dir_b] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::create_dir_all(dir_a.join(".stfolder")).unwrap();
    std::fs::create_dir_all(dir_b.join(".stfolder")).unwrap();
    std::fs::write(dir_a.join("hello.txt"), b"synced via oxisync engine!").unwrap();

    for h in [&home_a, &home_b] {
        assert!(
            Command::new("syncthing")
                .args(["generate", "--home"])
                .arg(h)
                .arg("--no-default-folder")
                .status()
                .unwrap()
                .success()
        );
    }
    let id_a = TlsIdentity::from_pem(
        &std::fs::read_to_string(home_a.join("cert.pem")).unwrap(),
        &std::fs::read_to_string(home_a.join("key.pem")).unwrap(),
    )
    .unwrap();
    let id_b = TlsIdentity::from_pem(
        &std::fs::read_to_string(home_b.join("cert.pem")).unwrap(),
        &std::fs::read_to_string(home_b.join("key.pem")).unwrap(),
    )
    .unwrap();

    let ignores = IgnoreMatcher::default();
    let files_a = scan_with_versions(
        &dir_a,
        ".stfolder",
        &ignores,
        short_device_id(id_a.device_id.as_bytes()),
        0,
    )
    .unwrap();
    let files_b = scan_with_versions(
        &dir_b,
        ".stfolder",
        &ignores,
        short_device_id(id_b.device_id.as_bytes()),
        0,
    )
    .unwrap();

    let cc = ClusterConfig {
        folders: vec![Folder {
            id: "shared".to_owned(),
            devices: vec![
                Device {
                    id: id_a.device_id.as_bytes().to_vec(),
                    index_id: 1,
                    ..Device::default()
                },
                Device {
                    id: id_b.device_id.as_bytes().to_vec(),
                    index_id: 2,
                    ..Device::default()
                },
            ],
            ..Folder::default()
        }],
        secondary: false,
    };

    let bind: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = BepTcpListener::bind(bind, &id_a, Some(vec![id_b.device_id]))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();

    let cc_srv = cc.clone();
    let dir_a_srv = dir_a.clone();
    let srv = tokio::spawn(async move {
        let (_peer, mut conn) = listener.accept().await.unwrap();
        let mut store = MetadataStore::open_in_memory().unwrap();
        let _ = sync_folder_with_peer(
            &mut conn,
            &Hello {
                device_name: "a".to_owned(),
                client_name: "oxisync".to_owned(),
                client_version: "v0.1.0".to_owned(),
            },
            &cc_srv,
            "shared",
            &dir_a_srv,
            &files_a,
            &mut store,
            FolderType::SendReceive,
            1000,
        )
        .await
        .unwrap();
        // Serve block requests triggered by peer B.
        for _ in 0..8 {
            let Ok(Ok(msg)) =
                tokio::time::timeout(std::time::Duration::from_millis(500), conn.recv_message())
                    .await
            else {
                break;
            };
            match msg {
                BepMessage::Request(req) => {
                    let resp = oxisync_engine::handle_block_request(&dir_a_srv, &req);
                    let _ = conn
                        .send_message(&BepMessage::Response(resp), MessageCompression::None)
                        .await;
                }
                BepMessage::Close(_) => break,
                _ => {}
            }
        }
    });

    let mut conn = connect_tcp(addr, id_a.device_id, &id_b).await.unwrap();
    let mut store_b = MetadataStore::open_in_memory().unwrap();
    let summary = sync_folder_with_peer(
        &mut conn,
        &Hello {
            device_name: "b".to_owned(),
            client_name: "oxisync".to_owned(),
            client_version: "v0.1.0".to_owned(),
        },
        &cc,
        "shared",
        &dir_b,
        &files_b,
        &mut store_b,
        FolderType::SendReceive,
        1000,
    )
    .await
    .unwrap();
    let _ = conn
        .send_message(
            &BepMessage::Close(Close {
                reason: "done".to_owned(),
            }),
            MessageCompression::None,
        )
        .await;
    srv.await.unwrap();

    assert_eq!(summary.files_pulled, 1);
    assert_eq!(
        std::fs::read(dir_b.join("hello.txt")).unwrap(),
        b"synced via oxisync engine!"
    );
    let _ = std::fs::remove_dir_all(&base);
}
