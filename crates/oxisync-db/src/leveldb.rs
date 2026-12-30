//! Read-only LevelDB-to-SQLite migrator for Syncthing v1 (`index-v0.14.0.db`).
//!
//! Reads LevelDB SSTables (`.ldb`/`.sst`) and write-ahead `.log` records strictly
//! read-only, replays the latest internal sequence state per key, extracts
//! Syncthing folder/device mappings and `FileInfo` records, and imports them into
//! [`MetadataStore`]. Optionally writes a `.migrated` marker file without ever
//! modifying the original LevelDB files.

use std::collections::BTreeMap;
use std::path::Path;

use oxisync_identity::DeviceId;
use oxisync_proto::{BepMessage, MessageType};

use crate::store::MetadataStore;
use crate::{DbError, snappy};

/// LevelDB SSTable footer magic (`0xdb4775248b80fb57`).
const TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;
const FOOTER_SIZE: usize = 48;
const BLOCK_TRAILER_SIZE: usize = 5;
const LOG_BLOCK_SIZE: usize = 32 * 1024;
const LOG_HEADER_SIZE: usize = 7;

/// Syncthing LevelDB key prefixes (`lib/db/keyer.go`).
const KEY_TYPE_DEVICE: u8 = 0;
const KEY_TYPE_FOLDER_IDX: u8 = 6;
const KEY_TYPE_DEVICE_IDX: u8 = 7;

/// Summary produced by [`migrate_leveldb_dir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MigrationReport {
    /// Number of folders imported.
    pub folders: usize,
    /// Number of devices imported.
    pub devices: usize,
    /// Number of `FileInfo` records imported.
    pub files: usize,
    /// Number of unrelated/non-file LevelDB keys skipped.
    pub skipped_keys: usize,
}

/// Versioned key entry decoded from a LevelDB SSTable or WAL record.
#[derive(Debug, Clone)]
pub struct VersionedValue {
    /// LevelDB internal sequence number.
    pub seq: u64,
    /// Value bytes (`None` represents a tombstone deletion).
    pub value: Option<Vec<u8>>,
}

/// Migrates a Syncthing v1 LevelDB directory strictly read-only into `store`.
///
/// If `write_marker` is `true`, creates a sibling `<dir>.migrated` marker file
/// (never modifies any file inside `leveldb_dir`).
///
/// # Errors
/// Returns [`DbError`] on missing `CURRENT`, corrupt SSTable/WAL, or SQLite errors.
pub fn migrate_leveldb_dir(
    leveldb_dir: impl AsRef<Path>,
    store: &mut MetadataStore,
    now_unix_s: i64,
    write_marker: bool,
) -> Result<MigrationReport, DbError> {
    let dir = leveldb_dir.as_ref();
    let kv = read_leveldb_snapshot(dir)?;
    let report = import_syncthing_kv(&kv, store, now_unix_s)?;

    if write_marker {
        let mut marker_os = dir.as_os_str().to_os_string();
        marker_os.push(".migrated");
        let marker_path = Path::new(&marker_os);
        let note = format!(
            "migrated_folders={} migrated_devices={} migrated_files={}\n",
            report.folders, report.devices, report.files
        );
        std::fs::write(marker_path, note)?;
    }

    Ok(report)
}

/// Imports decoded Syncthing LevelDB key-value pairs into [`MetadataStore`].
///
/// # Errors
/// Returns [`DbError`] on SQLite failures.
pub fn import_syncthing_kv(
    kv: &BTreeMap<Vec<u8>, Vec<u8>>,
    store: &mut MetadataStore,
    now_unix_s: i64,
) -> Result<MigrationReport, DbError> {
    let mut folder_idx: BTreeMap<u32, String> = BTreeMap::new();
    let mut device_idx: BTreeMap<u32, DeviceId> = BTreeMap::new();

    for (key, val) in kv {
        let Some((&prefix, rest)) = key.split_first() else {
            continue;
        };
        if prefix == KEY_TYPE_FOLDER_IDX && rest.len() == 4 {
            let idx = u32::from_be_bytes([
                rest.first().copied().unwrap_or(0),
                rest.get(1).copied().unwrap_or(0),
                rest.get(2).copied().unwrap_or(0),
                rest.get(3).copied().unwrap_or(0),
            ]);
            if let Ok(name) = std::str::from_utf8(val) {
                store.ensure_folder(name)?;
                folder_idx.insert(idx, name.to_owned());
            }
        } else if prefix == KEY_TYPE_DEVICE_IDX && rest.len() == 4 && val.len() == 32 {
            let idx = u32::from_be_bytes([
                rest.first().copied().unwrap_or(0),
                rest.get(1).copied().unwrap_or(0),
                rest.get(2).copied().unwrap_or(0),
                rest.get(3).copied().unwrap_or(0),
            ]);
            let mut arr = [0u8; 32];
            arr.copy_from_slice(val);
            let dev = DeviceId::from_bytes(arr);
            store.ensure_device(dev)?;
            device_idx.insert(idx, dev);
        }
    }

    let mut report = MigrationReport {
        folders: folder_idx.len(),
        devices: device_idx.len(),
        files: 0,
        skipped_keys: 0,
    };

    for (key, val) in kv {
        let Some((&prefix, rest)) = key.split_first() else {
            continue;
        };
        if prefix != KEY_TYPE_DEVICE || rest.len() < 8 {
            if prefix != KEY_TYPE_FOLDER_IDX && prefix != KEY_TYPE_DEVICE_IDX {
                report.skipped_keys += 1;
            }
            continue;
        }
        let fidx = u32::from_be_bytes([
            rest.first().copied().unwrap_or(0),
            rest.get(1).copied().unwrap_or(0),
            rest.get(2).copied().unwrap_or(0),
            rest.get(3).copied().unwrap_or(0),
        ]);
        let didx = u32::from_be_bytes([
            rest.get(4).copied().unwrap_or(0),
            rest.get(5).copied().unwrap_or(0),
            rest.get(6).copied().unwrap_or(0),
            rest.get(7).copied().unwrap_or(0),
        ]);
        let (Some(folder), Some(&device)) = (folder_idx.get(&fidx), device_idx.get(&didx)) else {
            report.skipped_keys += 1;
            continue;
        };

        // Try decoding value directly as FileInfo protobuf (wrapped in Index field 2 or raw).
        let wrapped = wrap_file_info_in_index(val);
        if let Ok(BepMessage::Index(mut idx)) =
            BepMessage::decode_payload(MessageType::Index, &wrapped)
            && let Some(info) = idx.files.pop()
            && !info.name.is_empty()
        {
            store.upsert_file(folder, device, &info, now_unix_s)?;
            report.files += 1;
        } else {
            report.skipped_keys += 1;
        }
    }

    Ok(report)
}

fn wrap_file_info_in_index(raw_file_info: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + raw_file_info.len());
    out.push((2 << 3) | 2); // field 2, length-delimited
    let mut len = raw_file_info.len() as u64;
    loop {
        let b = (len & 0x7F) as u8;
        len >>= 7;
        if len == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
    out.extend_from_slice(raw_file_info);
    out
}

/// Reads all live key-value pairs from a LevelDB directory (read-only).
///
/// # Errors
/// Returns [`DbError`] if `CURRENT` or any table/log file cannot be decoded.
pub fn read_leveldb_snapshot(dir: &Path) -> Result<BTreeMap<Vec<u8>, Vec<u8>>, DbError> {
    let current = std::fs::read_to_string(dir.join("CURRENT"))?;
    let manifest_name = current.trim();
    if manifest_name.is_empty() {
        return Err(DbError::CorruptLevelDb("empty CURRENT file".to_owned()));
    }

    let mut merged: BTreeMap<Vec<u8>, VersionedValue> = BTreeMap::new();

    // Parse all `.ldb` / `.sst` files present in the directory.
    let mut entries: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();

    for path in &entries {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext == "ldb" || ext == "sst" {
            let data = std::fs::read(path)?;
            read_sstable(&data, &mut merged)?;
        }
    }

    // Apply `.log` WAL write-batches on top (newer sequence numbers win).
    for path in &entries {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext == "log" {
            let data = std::fs::read(path)?;
            read_wal_log(&data, &mut merged)?;
        }
    }

    let mut out = BTreeMap::new();
    for (k, v) in merged {
        if let Some(val) = v.value {
            out.insert(k, val);
        }
    }
    Ok(out)
}

/// Decodes a single LevelDB SSTable buffer into `merged` (highest sequence wins).
///
/// # Errors
/// Returns [`DbError::CorruptLevelDb`] on invalid footer magic or corrupt blocks.
pub fn read_sstable(
    data: &[u8],
    merged: &mut BTreeMap<Vec<u8>, VersionedValue>,
) -> Result<(), DbError> {
    if data.len() < FOOTER_SIZE {
        return Err(DbError::CorruptLevelDb(
            "SSTable shorter than 48-byte footer".to_owned(),
        ));
    }
    let footer = data
        .get(data.len() - FOOTER_SIZE..)
        .ok_or_else(|| DbError::CorruptLevelDb("invalid SSTable footer slice".to_owned()))?;
    let magic_bytes = footer
        .get(FOOTER_SIZE - 8..)
        .ok_or_else(|| DbError::CorruptLevelDb("missing SSTable magic".to_owned()))?;
    let magic = u64::from_le_bytes([
        magic_bytes.first().copied().unwrap_or(0),
        magic_bytes.get(1).copied().unwrap_or(0),
        magic_bytes.get(2).copied().unwrap_or(0),
        magic_bytes.get(3).copied().unwrap_or(0),
        magic_bytes.get(4).copied().unwrap_or(0),
        magic_bytes.get(5).copied().unwrap_or(0),
        magic_bytes.get(6).copied().unwrap_or(0),
        magic_bytes.get(7).copied().unwrap_or(0),
    ]);
    if magic != TABLE_MAGIC {
        return Err(DbError::CorruptLevelDb(format!(
            "invalid SSTable magic: 0x{magic:016x}"
        )));
    }

    // Footer contains: metaindex handle, index handle, padding, 8-byte magic.
    let (_meta_off, _meta_sz, after_meta) = decode_block_handle(footer)?;
    let (idx_off, idx_sz, _) = decode_block_handle(after_meta)?;
    let index_block = read_block(data, idx_off, idx_sz)?;

    for (_, handle_bytes) in iter_block_entries(&index_block)? {
        let (blk_off, blk_sz, _) = decode_block_handle(&handle_bytes)?;
        let data_block = read_block(data, blk_off, blk_sz)?;
        for (internal_key, value) in iter_block_entries(&data_block)? {
            apply_internal_key(internal_key, value, merged);
        }
    }
    Ok(())
}

fn read_wal_log(
    data: &[u8],
    merged: &mut BTreeMap<Vec<u8>, VersionedValue>,
) -> Result<(), DbError> {
    let mut assembled = Vec::new();
    for chunk in data.chunks(LOG_BLOCK_SIZE) {
        let mut rest = chunk;
        while rest.len() >= LOG_HEADER_SIZE {
            let Some((hdr, after_hdr)) = rest.split_at_checked(LOG_HEADER_SIZE) else {
                break;
            };
            let len = usize::from(u16::from_le_bytes([
                hdr.get(4).copied().unwrap_or(0),
                hdr.get(5).copied().unwrap_or(0),
            ]));
            let rec_type = hdr.get(6).copied().unwrap_or(0);
            if rec_type == 0 && len == 0 {
                break;
            }
            let Some((payload, tail)) = after_hdr.split_at_checked(len) else {
                break;
            };
            rest = tail;
            match rec_type {
                // FULL
                1 => {
                    apply_write_batch(payload, merged);
                    assembled.clear();
                }
                // FIRST
                2 => {
                    assembled.clear();
                    assembled.extend_from_slice(payload);
                }
                // MIDDLE
                3 => assembled.extend_from_slice(payload),
                // LAST
                4 => {
                    assembled.extend_from_slice(payload);
                    apply_write_batch(&assembled, merged);
                    assembled.clear();
                }
                _ => break,
            }
        }
    }
    Ok(())
}

fn apply_write_batch(batch: &[u8], merged: &mut BTreeMap<Vec<u8>, VersionedValue>) {
    if batch.len() < 12 {
        return;
    }
    let mut seq = u64::from_le_bytes([
        batch.first().copied().unwrap_or(0),
        batch.get(1).copied().unwrap_or(0),
        batch.get(2).copied().unwrap_or(0),
        batch.get(3).copied().unwrap_or(0),
        batch.get(4).copied().unwrap_or(0),
        batch.get(5).copied().unwrap_or(0),
        batch.get(6).copied().unwrap_or(0),
        batch.get(7).copied().unwrap_or(0),
    ]);
    let count = u32::from_le_bytes([
        batch.get(8).copied().unwrap_or(0),
        batch.get(9).copied().unwrap_or(0),
        batch.get(10).copied().unwrap_or(0),
        batch.get(11).copied().unwrap_or(0),
    ]);
    let Some(mut rest) = batch.get(12..) else {
        return;
    };
    for _ in 0..count {
        let Some((&kind, after_kind)) = rest.split_first() else {
            break;
        };
        rest = after_kind;
        let Ok((key_len, after_klen)) = read_varint32(rest) else {
            break;
        };
        let Some((key, after_key)) = after_klen.split_at_checked(key_len) else {
            break;
        };
        rest = after_key;
        match kind {
            // Put
            1 => {
                let Ok((val_len, after_vlen)) = read_varint32(rest) else {
                    break;
                };
                let Some((val, tail)) = after_vlen.split_at_checked(val_len) else {
                    break;
                };
                rest = tail;
                insert_if_newer(merged, key.to_vec(), seq, Some(val.to_vec()));
            }
            // Delete
            0 => insert_if_newer(merged, key.to_vec(), seq, None),
            _ => break,
        }
        seq = seq.saturating_add(1);
    }
}

fn apply_internal_key(
    internal_key: Vec<u8>,
    value: Vec<u8>,
    merged: &mut BTreeMap<Vec<u8>, VersionedValue>,
) {
    if internal_key.len() < 8 {
        return;
    }
    let split = internal_key.len() - 8;
    let Some((user_key, tag_bytes)) = internal_key.split_at_checked(split) else {
        return;
    };
    let tag = u64::from_le_bytes([
        tag_bytes.first().copied().unwrap_or(0),
        tag_bytes.get(1).copied().unwrap_or(0),
        tag_bytes.get(2).copied().unwrap_or(0),
        tag_bytes.get(3).copied().unwrap_or(0),
        tag_bytes.get(4).copied().unwrap_or(0),
        tag_bytes.get(5).copied().unwrap_or(0),
        tag_bytes.get(6).copied().unwrap_or(0),
        tag_bytes.get(7).copied().unwrap_or(0),
    ]);
    let seq = tag >> 8;
    let kind = tag & 0xFF;
    let val = if kind == 1 { Some(value) } else { None };
    insert_if_newer(merged, user_key.to_vec(), seq, val);
}

fn insert_if_newer(
    merged: &mut BTreeMap<Vec<u8>, VersionedValue>,
    key: Vec<u8>,
    seq: u64,
    value: Option<Vec<u8>>,
) {
    let should_replace = merged.get(&key).is_none_or(|prev| seq >= prev.seq);
    if should_replace {
        merged.insert(key, VersionedValue { seq, value });
    }
}

fn read_block(data: &[u8], offset: usize, size: usize) -> Result<Vec<u8>, DbError> {
    let total = size
        .checked_add(BLOCK_TRAILER_SIZE)
        .ok_or_else(|| DbError::CorruptLevelDb("block size overflow".to_owned()))?;
    let end = offset
        .checked_add(total)
        .ok_or_else(|| DbError::CorruptLevelDb("block range overflow".to_owned()))?;
    let slice = data
        .get(offset..end)
        .ok_or_else(|| DbError::CorruptLevelDb("block out of bounds".to_owned()))?;
    let raw = slice
        .get(..size)
        .ok_or_else(|| DbError::CorruptLevelDb("invalid block payload".to_owned()))?;
    let comp = slice.get(size).copied().unwrap_or(255);
    match comp {
        0 => Ok(raw.to_vec()),
        1 => snappy::decompress(raw),
        other => Err(DbError::CorruptLevelDb(format!(
            "unsupported LevelDB block compression {other}"
        ))),
    }
}

type KvEntry = (Vec<u8>, Vec<u8>);

fn iter_block_entries(block: &[u8]) -> Result<Vec<KvEntry>, DbError> {
    if block.len() < 4 {
        return Err(DbError::CorruptLevelDb(
            "block shorter than restart count".to_owned(),
        ));
    }
    let count_pos = block.len() - 4;
    let count_b = block
        .get(count_pos..)
        .ok_or_else(|| DbError::CorruptLevelDb("missing restart count".to_owned()))?;
    let num_restarts = u32::from_le_bytes([
        count_b.first().copied().unwrap_or(0),
        count_b.get(1).copied().unwrap_or(0),
        count_b.get(2).copied().unwrap_or(0),
        count_b.get(3).copied().unwrap_or(0),
    ]) as usize;
    let restarts_bytes = num_restarts
        .checked_mul(4)
        .and_then(|n| n.checked_add(4))
        .ok_or_else(|| DbError::CorruptLevelDb("restart array overflow".to_owned()))?;
    if restarts_bytes > block.len() {
        return Err(DbError::CorruptLevelDb(
            "restart array larger than block".to_owned(),
        ));
    }
    let mut rest = block
        .get(..block.len() - restarts_bytes)
        .ok_or_else(|| DbError::CorruptLevelDb("invalid block entries slice".to_owned()))?;

    let mut entries = Vec::new();
    let mut prev_key: Vec<u8> = Vec::new();
    while !rest.is_empty() {
        let (shared, r1) = read_varint32(rest)?;
        let (unshared, r2) = read_varint32(r1)?;
        let (val_len, r3) = read_varint32(r2)?;
        let Some((key_delta, r4)) = r3.split_at_checked(unshared) else {
            return Err(DbError::CorruptLevelDb("truncated block key".to_owned()));
        };
        let Some((val, r5)) = r4.split_at_checked(val_len) else {
            return Err(DbError::CorruptLevelDb("truncated block value".to_owned()));
        };
        rest = r5;

        let shared_prefix = prev_key
            .get(..shared)
            .ok_or_else(|| DbError::CorruptLevelDb("invalid shared key prefix".to_owned()))?;
        let mut full_key = Vec::with_capacity(shared.saturating_add(unshared));
        full_key.extend_from_slice(shared_prefix);
        full_key.extend_from_slice(key_delta);
        prev_key.clone_from(&full_key);
        entries.push((full_key, val.to_vec()));
    }
    Ok(entries)
}

fn decode_block_handle(input: &[u8]) -> Result<(usize, usize, &[u8]), DbError> {
    let (off, r1) = read_varint64(input)?;
    let (sz, r2) = read_varint64(r1)?;
    let off_u = usize::try_from(off)
        .map_err(|_| DbError::CorruptLevelDb("block offset overflow".to_owned()))?;
    let sz_u = usize::try_from(sz)
        .map_err(|_| DbError::CorruptLevelDb("block size overflow".to_owned()))?;
    Ok((off_u, sz_u, r2))
}

fn read_varint32(input: &[u8]) -> Result<(usize, &[u8]), DbError> {
    let (v, rest) = read_varint64(input)?;
    let v32 =
        u32::try_from(v).map_err(|_| DbError::CorruptLevelDb("varint32 overflow".to_owned()))?;
    Ok((v32 as usize, rest))
}

fn read_varint64(mut input: &[u8]) -> Result<(u64, &[u8]), DbError> {
    let mut val = 0u64;
    for shift_idx in 0u32..10 {
        let Some((&b, tail)) = input.split_first() else {
            return Err(DbError::CorruptLevelDb("truncated varint".to_owned()));
        };
        input = tail;
        if shift_idx == 9 && b > 1 {
            return Err(DbError::CorruptLevelDb("varint overflow".to_owned()));
        }
        val |= u64::from(b & 0x7F) << (shift_idx * 7);
        if (b & 0x80) == 0 {
            return Ok((val, input));
        }
    }
    Err(DbError::CorruptLevelDb(
        "varint exceeded 10 bytes".to_owned(),
    ))
}
