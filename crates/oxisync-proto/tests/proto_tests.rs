//! Wire-layout, roundtrip, compression, and state-machine tests for `oxisync-proto`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use oxisync_proto::{
    BepMessage, BepSession, BlockInfo, Close, ClusterConfig, Compression, Counter, Device,
    DownloadProgress, ErrorCode, FileDownloadProgressUpdate, FileDownloadProgressUpdateType,
    FileInfo, FileInfoType, Folder, HELLO_MAGIC, Hello, Index, MAX_MESSAGE_SIZE,
    MessageCompression, ProtoError, Request, Response, SessionState, Vector, decode_hello,
    decode_message, encode_hello, encode_message,
};

fn sample_messages() -> Vec<BepMessage> {
    let vec = Vector {
        counters: vec![
            Counter { id: 1, value: 42 },
            Counter {
                id: 0x1234_5678,
                value: 7,
            },
        ],
    };
    vec![
        BepMessage::ClusterConfig(ClusterConfig {
            folders: vec![Folder {
                id: "docs".to_owned(),
                label: "Documents".to_owned(),
                read_only: false,
                ignore_permissions: true,
                ignore_delete: false,
                disable_temp_indexes: false,
                paused: false,
                devices: vec![Device {
                    id: vec![0xAB; 32],
                    name: "laptop".to_owned(),
                    addresses: vec!["tcp://10.0.0.1:22000".to_owned()],
                    compression: Compression::Metadata,
                    cert_name: "syncthing".to_owned(),
                    max_sequence: 123,
                    introducer: true,
                    index_id: 99,
                    skip_introduction_removals: false,
                    encryption_password_token: vec![1, 2, 3],
                }],
            }],
            secondary: true,
        }),
        BepMessage::Index(Index {
            folder: "docs".to_owned(),
            files: vec![FileInfo {
                name: "sub/report.pdf".to_owned(),
                file_type: FileInfoType::File,
                size: 4096,
                permissions: 0o644,
                modified_s: 1_700_000_000,
                deleted: false,
                invalid: false,
                no_permissions: false,
                version: vec.clone(),
                sequence: 5,
                modified_ns: 123_456,
                modified_by: 1,
                block_size: 131_072,
                blocks: vec![BlockInfo {
                    offset: 0,
                    size: 4096,
                    hash: vec![0x55; 32],
                    weak_hash: 0,
                }],
                symlink_target: String::new(),
                encrypted: Vec::new(),
            }],
        }),
        BepMessage::IndexUpdate(Index {
            folder: "docs".to_owned(),
            files: vec![FileInfo {
                name: "old.txt".to_owned(),
                deleted: true,
                sequence: 6,
                ..FileInfo::default()
            }],
        }),
        BepMessage::Request(Request {
            id: 7,
            folder: "docs".to_owned(),
            name: "sub/report.pdf".to_owned(),
            offset: 0,
            size: 4096,
            hash: vec![0x55; 32],
            from_temporary: true,
        }),
        BepMessage::Response(Response {
            id: 7,
            data: vec![0x42; 512],
            code: ErrorCode::NoError,
        }),
        BepMessage::DownloadProgress(DownloadProgress {
            folder: "docs".to_owned(),
            updates: vec![FileDownloadProgressUpdate {
                update_type: FileDownloadProgressUpdateType::Append,
                name: "big.bin".to_owned(),
                version: vec,
                block_indexes: vec![0, 1, 5, 12],
            }],
        }),
        BepMessage::Ping,
        BepMessage::Close(Close {
            reason: "shutdown".to_owned(),
        }),
    ]
}

#[test]
fn hello_wire_layout_and_roundtrip() {
    let hello = Hello {
        device_name: "oxisync-test".to_owned(),
        client_name: "oxisync".to_owned(),
        client_version: "v0.1.0".to_owned(),
    };
    let wire = encode_hello(&hello).unwrap();
    assert_eq!(&wire[..4], &HELLO_MAGIC.to_be_bytes());
    let declared_len = u16::from_be_bytes([wire[4], wire[5]]) as usize;
    assert_eq!(declared_len + 6, wire.len());

    // Partial buffer returns Ok(None).
    assert_eq!(decode_hello(&wire[..wire.len() - 1]).unwrap(), None);

    let (decoded, consumed) = decode_hello(&wire).unwrap().unwrap();
    assert_eq!(consumed, wire.len());
    assert_eq!(decoded, hello);

    let mut bad = wire;
    bad[0] ^= 0xFF;
    assert!(matches!(
        decode_hello(&bad),
        Err(ProtoError::InvalidHelloMagic(_))
    ));
}

#[test]
fn all_bep_messages_roundtrip_none_and_lz4() {
    for msg in sample_messages() {
        for comp in [MessageCompression::None, MessageCompression::Lz4] {
            let encoded = encode_message(&msg, comp).unwrap();
            assert_eq!(decode_message(&encoded[..encoded.len() - 1]).unwrap(), None);
            let (decoded, consumed) = decode_message(&encoded).unwrap().unwrap();
            assert_eq!(consumed, encoded.len());
            assert_eq!(decoded, msg);
        }
    }
}

#[test]
fn lz4_frame_rejects_decompression_bomb() {
    let ping = encode_message(&BepMessage::Ping, MessageCompression::Lz4).unwrap();
    let hdr_len = u16::from_be_bytes([ping[0], ping[1]]) as usize;
    let body_start = 2 + hdr_len + 4;
    let mut bomb = ping;
    let huge = u32::try_from(MAX_MESSAGE_SIZE + 1).unwrap().to_be_bytes();
    bomb[body_start..body_start + 4].copy_from_slice(&huge);
    assert!(matches!(
        decode_message(&bomb),
        Err(ProtoError::MessageTooLarge { .. })
    ));
}

#[test]
fn session_enforces_bep_handshake_and_close_order() {
    let mut s = BepSession::new();
    assert_eq!(s.state(), &SessionState::AwaitHello);
    assert!(s.on_message(&BepMessage::Ping).is_err());

    let hello = Hello {
        device_name: "peer".to_owned(),
        client_name: "syncthing".to_owned(),
        client_version: "v1.27.2".to_owned(),
    };
    s.on_hello(hello.clone()).unwrap();
    assert!(matches!(s.state(), SessionState::AwaitClusterConfig { .. }));
    assert!(s.on_message(&BepMessage::Ping).is_err());

    s.on_message(&BepMessage::ClusterConfig(ClusterConfig {
        folders: Vec::new(),
        secondary: true,
    }))
    .unwrap();
    assert_eq!(
        s.state(),
        &SessionState::Active {
            peer_hello: hello,
            secondary: true
        }
    );
    s.on_message(&BepMessage::Ping).unwrap();
    s.on_message(&BepMessage::Close(Close {
        reason: "bye".to_owned(),
    }))
    .unwrap();
    assert!(matches!(s.state(), SessionState::Closed { .. }));
    assert!(s.on_message(&BepMessage::Ping).is_err());
}

#[test]
fn wire_decoder_skips_unknown_fields_and_rejects_bad_varint() {
    // Field 99 (varint = 150) followed by field 1 (string = "ok").
    let mut bytes = vec![0x98, 0x06, 0x96, 0x01];
    bytes.extend_from_slice(&[0x0A, 0x02, b'o', b'k']);
    let decoded = Hello::decode(&bytes).unwrap();
    assert_eq!(decoded.device_name, "ok");

    // Truncated varint inside tag.
    assert!(Hello::decode(&[0x80]).is_err());
}
