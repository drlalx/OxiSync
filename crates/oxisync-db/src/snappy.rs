//! Minimal, panic-free Snappy raw block decompressor (for LevelDB SSTable blocks).
//!
//! Enforces a hard output size cap to prevent memory-exhaustion bombs.

use crate::DbError;

/// Maximum permitted decompressed LevelDB block size (16 MiB).
pub const MAX_SNAPPY_OUTPUT: usize = 16 * 1024 * 1024;

/// Decompresses a Snappy-compressed byte slice (as used inside LevelDB SSTables).
///
/// # Errors
/// Returns [`DbError::CorruptLevelDb`] if the input is truncated, references
/// an out-of-range back-reference, or declares an output larger than
/// [`MAX_SNAPPY_OUTPUT`].
pub fn decompress(input: &[u8]) -> Result<Vec<u8>, DbError> {
    let (expected_len_u64, mut rest) = read_varint(input)?;
    let expected_len = usize::try_from(expected_len_u64)
        .map_err(|_| DbError::CorruptLevelDb("snappy length overflow".to_owned()))?;
    if expected_len > MAX_SNAPPY_OUTPUT {
        return Err(DbError::CorruptLevelDb(format!(
            "snappy output {expected_len} exceeds limit {MAX_SNAPPY_OUTPUT}"
        )));
    }

    let mut out = Vec::with_capacity(expected_len.min(64 * 1024));
    while let Some((&tag, after_tag)) = rest.split_first() {
        rest = after_tag;
        match tag & 0x03 {
            // Literal
            0 => {
                let len_code = (tag >> 2) as usize;
                let lit_len = if len_code < 60 {
                    len_code + 1
                } else {
                    let nbytes = len_code - 59;
                    let Some((len_bytes, tail)) = rest.split_at_checked(nbytes) else {
                        return Err(DbError::CorruptLevelDb(
                            "truncated snappy literal length".to_owned(),
                        ));
                    };
                    rest = tail;
                    let mut v = 0usize;
                    for (i, &b) in len_bytes.iter().enumerate() {
                        v |= usize::from(b) << (i * 8);
                    }
                    v.checked_add(1).ok_or_else(|| {
                        DbError::CorruptLevelDb("snappy literal length overflow".to_owned())
                    })?
                };
                let Some((lit, tail)) = rest.split_at_checked(lit_len) else {
                    return Err(DbError::CorruptLevelDb(
                        "truncated snappy literal data".to_owned(),
                    ));
                };
                rest = tail;
                ensure_capacity(&out, lit.len(), expected_len)?;
                out.extend_from_slice(lit);
            }
            // Copy with 1-byte offset
            1 => {
                let Some((&lo, tail)) = rest.split_first() else {
                    return Err(DbError::CorruptLevelDb("truncated snappy copy1".to_owned()));
                };
                rest = tail;
                let len = usize::from((tag >> 2) & 0x07) + 4;
                let offset = (usize::from(tag >> 5) << 8) | usize::from(lo);
                copy_from_output(&mut out, offset, len, expected_len)?;
            }
            // Copy with 2-byte offset
            2 => {
                let Some((off_b, tail)) = rest.split_at_checked(2) else {
                    return Err(DbError::CorruptLevelDb("truncated snappy copy2".to_owned()));
                };
                rest = tail;
                let len = usize::from(tag >> 2) + 1;
                let offset = usize::from(u16::from_le_bytes([
                    off_b.first().copied().unwrap_or(0),
                    off_b.get(1).copied().unwrap_or(0),
                ]));
                copy_from_output(&mut out, offset, len, expected_len)?;
            }
            // Copy with 4-byte offset
            _ => {
                let Some((off_b, tail)) = rest.split_at_checked(4) else {
                    return Err(DbError::CorruptLevelDb("truncated snappy copy4".to_owned()));
                };
                rest = tail;
                let len = usize::from(tag >> 2) + 1;
                let offset_u32 = u32::from_le_bytes([
                    off_b.first().copied().unwrap_or(0),
                    off_b.get(1).copied().unwrap_or(0),
                    off_b.get(2).copied().unwrap_or(0),
                    off_b.get(3).copied().unwrap_or(0),
                ]);
                let offset = usize::try_from(offset_u32)
                    .map_err(|_| DbError::CorruptLevelDb("snappy offset overflow".to_owned()))?;
                copy_from_output(&mut out, offset, len, expected_len)?;
            }
        }
    }

    if out.len() != expected_len {
        return Err(DbError::CorruptLevelDb(format!(
            "snappy length mismatch: expected {expected_len}, got {}",
            out.len()
        )));
    }
    Ok(out)
}

fn read_varint(mut input: &[u8]) -> Result<(u64, &[u8]), DbError> {
    let mut val = 0u64;
    for shift_idx in 0u32..10 {
        let Some((&b, tail)) = input.split_first() else {
            return Err(DbError::CorruptLevelDb(
                "truncated snappy length varint".to_owned(),
            ));
        };
        input = tail;
        if shift_idx == 9 && b > 1 {
            return Err(DbError::CorruptLevelDb(
                "snappy length varint overflow".to_owned(),
            ));
        }
        val |= u64::from(b & 0x7F) << (shift_idx * 7);
        if (b & 0x80) == 0 {
            return Ok((val, input));
        }
    }
    Err(DbError::CorruptLevelDb(
        "snappy varint exceeded 10 bytes".to_owned(),
    ))
}

fn ensure_capacity(out: &[u8], add: usize, max: usize) -> Result<(), DbError> {
    let next = out
        .len()
        .checked_add(add)
        .ok_or_else(|| DbError::CorruptLevelDb("snappy output overflow".to_owned()))?;
    if next > max {
        return Err(DbError::CorruptLevelDb(
            "snappy output exceeded declared length".to_owned(),
        ));
    }
    Ok(())
}

fn copy_from_output(
    out: &mut Vec<u8>,
    offset: usize,
    len: usize,
    max: usize,
) -> Result<(), DbError> {
    if offset == 0 || offset > out.len() {
        return Err(DbError::CorruptLevelDb(
            "invalid snappy back-reference offset".to_owned(),
        ));
    }
    ensure_capacity(out, len, max)?;
    for _ in 0..len {
        let src_idx = out.len() - offset;
        let byte = out.get(src_idx).copied().ok_or_else(|| {
            DbError::CorruptLevelDb("snappy back-reference out of bounds".to_owned())
        })?;
        out.push(byte);
    }
    Ok(())
}
