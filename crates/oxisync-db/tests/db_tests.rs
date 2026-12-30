//! Tests for SQLite metadata storage, Snappy decompression, and read-only LevelDB migration.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use oxisync_db::{
    FolderCounts, MetadataStore, encode_file_info, import_syncthing_kv, migrate_leveldb_dir,
    read_sstable, snappy,
};
use oxisync_identity::DeviceId;
use oxisync_proto::{BlockInfo, Counter, FileInfo, FileInfoType, Vector};

fn sample_file(name: &str, seq: i64, size: i64, deleted: bool) -> FileInfo {
    FileInfo {
        name: name.to_owned(),
        file_type: FileInfoType::File,
        size,
        permissions: 0o644,
        modified_s: 1_700_000_000,
        deleted,
        version: Vector {
            counters: vec![Counter {
                id: 1,
                value: seq as u64,
            }],
        },
        sequence: seq,
        block_size: 131_072,
        blocks: vec![BlockInfo {
            offset: 0,
            size: size as i32,
            hash: vec![0xAA; 32],
            weak_hash: 0,
        }],
        ..FileInfo::default()
    }
}

#[test]
fn sqlite_crud_sequences_global_versions_and_retention() {
    let mut store = MetadataStore::open_in_memory().unwrap();
    let d1 = DeviceId::from_bytes([1; 32]);
    let d2 = DeviceId::from_bytes([2; 32]);

    let f1 = sample_file("a.txt", 1, 100, false);
    let f2 = sample_file("b.txt", 2, 250, false);
    let f3 = sample_file("old.txt", 3, 0, true);
    store
        .upsert_batch("docs", d1, &[f1.clone(), f2, f3], 1000)
        .unwrap();
    store
        .upsert_file("docs", d2, &sample_file("a.txt", 10, 120, false), 1500)
        .unwrap();

    assert_eq!(store.get_file("docs", d1, "a.txt").unwrap(), Some(f1));
    assert_eq!(store.list_folder_files("docs", d1).unwrap().len(), 3);
    assert_eq!(store.files_since_sequence("docs", d1, 1).unwrap().len(), 2);
    assert_eq!(store.global_versions("docs", "a.txt").unwrap().len(), 2);
    assert_eq!(
        store.folder_counts("docs").unwrap(),
        FolderCounts {
            live_files: 3,
            deleted_files: 1,
            live_bytes: 470,
        }
    );

    // Retention prunes tombstone older than cutoff (1000 < 1200).
    assert_eq!(store.prune_deleted_older_than(1200).unwrap(), 1);
    assert_eq!(store.get_file("docs", d1, "old.txt").unwrap(), None);
}

#[test]
fn snappy_decompresses_literal_and_copy1() {
    // Uncompressed length 10: literal "abcde" (5 bytes, tag=(4<<2)|0=16),
    // then copy1 len=5 ((5-4)<<2 | 1 = 5), offset=5 (0x05) -> "abcdeabcde".
    let input = [10u8, 16, b'a', b'b', b'c', b'd', b'e', 5, 5];
    assert_eq!(snappy::decompress(&input).unwrap(), b"abcdeabcde");

    // Reject oversized declared output (OOM guard).
    let huge = [0x80, 0x80, 0x80, 0x10]; // 33_554_432 > 16 MiB
    assert!(snappy::decompress(&huge).is_err());
}

fn push_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn build_raw_block(entries: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut b = Vec::new();
    for (k, v) in entries {
        push_varint(&mut b, 0); // shared=0
        push_varint(&mut b, k.len() as u64);
        push_varint(&mut b, v.len() as u64);
        b.extend_from_slice(k);
        b.extend_from_slice(v);
    }
    b.extend_from_slice(&0u32.to_le_bytes()); // restart[0]
    b.extend_from_slice(&1u32.to_le_bytes()); // 1 restart
    b
}

fn build_sstable(entries: &[(&[u8], &[u8])]) -> Vec<u8> {
    let data_blk = build_raw_block(entries);
    let mut out = Vec::new();
    out.extend_from_slice(&data_blk);
    out.push(0); // no compression
    out.extend_from_slice(&[0u8; 4]); // crc placeholder

    let mut data_handle = Vec::new();
    push_varint(&mut data_handle, 0);
    push_varint(&mut data_handle, data_blk.len() as u64);
    let idx_blk = build_raw_block(&[(b"z", &data_handle)]);
    let idx_off = out.len() as u64;
    out.extend_from_slice(&idx_blk);
    out.push(0);
    out.extend_from_slice(&[0u8; 4]);

    let mut footer = Vec::with_capacity(48);
    push_varint(&mut footer, 0); // metaindex off
    push_varint(&mut footer, 0); // metaindex sz
    push_varint(&mut footer, idx_off);
    push_varint(&mut footer, idx_blk.len() as u64);
    footer.resize(40, 0);
    footer.extend_from_slice(&0xdb47_7524_8b80_fb57u64.to_le_bytes());
    out.extend_from_slice(&footer);
    out
}

#[test]
fn migrates_synthetic_leveldb_dir_read_only_and_writes_marker() {
    let dir = std::env::temp_dir().join(format!("oxisync-ldb-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let dev = DeviceId::from_bytes([9; 32]);
    let mut f_idx_key = vec![6u8]; // KEY_TYPE_FOLDER_IDX
    f_idx_key.extend_from_slice(&1u32.to_be_bytes());
    let mut d_idx_key = vec![7u8]; // KEY_TYPE_DEVICE_IDX
    d_idx_key.extend_from_slice(&2u32.to_be_bytes());
    let mut file_key = vec![0u8]; // KEY_TYPE_DEVICE
    file_key.extend_from_slice(&1u32.to_be_bytes());
    file_key.extend_from_slice(&2u32.to_be_bytes());
    file_key.extend_from_slice(b"hello.txt");

    let fi_bytes = encode_file_info(&sample_file("hello.txt", 4, 42, false));
    // Extract inner FileInfo bytes (skip tag 0x12 + varint len).
    let raw_fi = &fi_bytes[2..];

    let mut ik1 = f_idx_key.clone();
    ik1.extend_from_slice(&((1u64 << 8) | 1).to_le_bytes());
    let mut ik2 = d_idx_key.clone();
    ik2.extend_from_slice(&((2u64 << 8) | 1).to_le_bytes());
    let mut ik3 = file_key.clone();
    ik3.extend_from_slice(&((3u64 << 8) | 1).to_le_bytes());

    let sst = build_sstable(&[(&ik1, b"notes"), (&ik2, dev.as_bytes()), (&ik3, raw_fi)]);
    std::fs::write(dir.join("CURRENT"), "MANIFEST-000001\n").unwrap();
    std::fs::write(dir.join("000005.ldb"), &sst).unwrap();

    let mut store = MetadataStore::open_in_memory().unwrap();
    let report = migrate_leveldb_dir(&dir, &mut store, 2000, true).unwrap();
    assert_eq!(report.folders, 1);
    assert_eq!(report.devices, 1);
    assert_eq!(report.files, 1);
    assert_eq!(
        store
            .get_file("notes", dev, "hello.txt")
            .unwrap()
            .unwrap()
            .size,
        42
    );

    let marker = std::path::PathBuf::from(format!("{}.migrated", dir.display()));
    assert!(marker.exists());

    // Direct read_sstable sanity + import_syncthing_kv test.
    let mut merged = BTreeMap::new();
    read_sstable(&sst, &mut merged).unwrap();
    assert_eq!(merged.len(), 3);
    let mut kv = BTreeMap::new();
    kv.insert(f_idx_key, b"notes".to_vec());
    kv.insert(d_idx_key, dev.as_bytes().to_vec());
    kv.insert(file_key, raw_fi.to_vec());
    let mut store2 = MetadataStore::open_in_memory().unwrap();
    assert_eq!(
        import_syncthing_kv(&kv, &mut store2, 2000).unwrap().files,
        1
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&marker);
}
