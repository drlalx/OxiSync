//! Filesystem abstraction, `.stfolder` markers, SHA-256 block scanner, atomic
//! writer, `.stversions` archiving, conflict resolution, and change watcher.

#![forbid(unsafe_code)]

mod atomic;
mod blocks;
mod conflict;
mod scanner;
mod versioning;
mod watcher;

use std::fmt;
use std::io;

pub use atomic::{
    TEMP_PREFIX, TEMP_SUFFIX, atomic_write_file, is_temp_file, safe_join, temp_name_for,
};
pub use blocks::{MAX_BLOCK_SIZE, MIN_BLOCK_SIZE, block_size_for_file, hash_file_blocks};
pub use conflict::{
    CONFLICT_MARKER, ConflictResolution, conflict_name, find_conflicts, is_conflict_file,
    original_path_for_conflict, resolve_conflict,
};
pub use scanner::{IGNORE_FILE, VERSIONS_DIR, ensure_marker, scan_folder};
pub use versioning::{
    VersioningPolicy, archive_file, cleanup_versions, strip_version_tag, versioned_file_name,
};
pub use watcher::FolderWatcher;

/// Errors produced by filesystem operations, scanning, or watching.
#[derive(Debug)]
pub enum FsError {
    /// Required folder marker (e.g. `.stfolder`) is missing.
    MissingMarker(String),
    /// Relative path attempted traversal or used invalid characters.
    InvalidPath(String),
    /// Filesystem watcher initialization failed.
    Watch(String),
    /// Underlying filesystem I/O error.
    Io(io::Error),
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingMarker(m) => write!(f, "missing folder marker '{m}'"),
            Self::InvalidPath(p) => write!(f, "invalid relative path '{p}'"),
            Self::Watch(msg) => write!(f, "filesystem watcher error: {msg}"),
            Self::Io(err) => write!(f, "filesystem I/O error: {err}"),
        }
    }
}

impl std::error::Error for FsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for FsError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
