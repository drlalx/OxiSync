//! Syncthing variable block sizing (128 KiB to 16 MiB) and streaming SHA-256 hashing.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use oxisync_proto::BlockInfo;
use sha2::{Digest, Sha256};

use crate::FsError;

/// Minimum Syncthing block size (128 KiB).
pub const MIN_BLOCK_SIZE: i32 = 128 * 1024;
/// Maximum Syncthing block size (16 MiB).
pub const MAX_BLOCK_SIZE: i32 = 16 * 1024 * 1024;
/// Target maximum number of blocks per file before doubling block size.
const TARGET_MAX_BLOCKS: u64 = 2000;

/// Computes Syncthing's canonical block size for a file of `file_size` bytes.
/// Starts at 128 KiB and doubles until `file_size <= 2000 * block_size` or 16 MiB.
#[must_use]
pub const fn block_size_for_file(file_size: u64) -> i32 {
    let mut bs = MIN_BLOCK_SIZE as u64;
    let max_bs = MAX_BLOCK_SIZE as u64;
    while bs < max_bs && file_size > bs.saturating_mul(TARGET_MAX_BLOCKS) {
        bs *= 2;
    }
    bs as i32
}

/// Streams `path` and produces `(block_size, blocks)` with SHA-256 digests.
///
/// # Errors
/// Returns [`FsError::Io`] if the file cannot be read.
pub fn hash_file_blocks(path: &Path) -> Result<(i32, Vec<BlockInfo>), FsError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let block_size = block_size_for_file(size);
    let bs_usize = block_size as usize;

    let mut blocks = Vec::new();
    let mut buf = vec![0u8; bs_usize];
    let mut offset = 0i64;

    loop {
        let mut filled = 0usize;
        while filled < bs_usize {
            let Some(dst) = buf.get_mut(filled..) else {
                break;
            };
            let n = file.read(dst)?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        let Some(chunk) = buf.get(..filled) else {
            break;
        };
        let digest = Sha256::digest(chunk);
        blocks.push(BlockInfo {
            offset,
            size: filled as i32,
            hash: digest.to_vec(),
            weak_hash: 0,
        });
        offset = offset.saturating_add(filled as i64);
    }

    Ok((block_size, blocks))
}
