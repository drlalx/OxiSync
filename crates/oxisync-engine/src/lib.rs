//! Sans-I/O synchronization coordinator: vector clocks, conflict winner
//! selection, folder sync planner, token-bucket rate limiter, and BEP sync driver.

#![forbid(unsafe_code)]

mod plan;
mod rate;
mod syncer;
mod version;

use std::fmt;
use std::io;

use oxisync_db::DbError;
use oxisync_fs::FsError;
use oxisync_net::NetError;

pub use plan::{SyncAction, plan_folder_sync};
pub use rate::RateLimiter;
pub use syncer::{
    SyncSummary, handle_block_request, pull_file_blocks, scan_with_versions, sync_folder_with_peer,
};
pub use version::{
    VersionOrdering, Winner, compare_vectors, increment_vector, merge_vectors,
    select_global_winner, short_device_id,
};

/// Errors produced during planning, block pulling, or peer synchronization.
#[derive(Debug)]
pub enum EngineError {
    /// Network or BEP transport failure.
    Net(NetError),
    /// Database persistence error.
    Db(DbError),
    /// Filesystem or marker error.
    Fs(FsError),
    /// Raw I/O error.
    Io(io::Error),
    /// Received block digest did not match advertised SHA-256 hash.
    HashMismatch(String),
    /// Peer returned a non-zero error code or closed unexpectedly.
    RemoteError(String),
    /// Timed out waiting for a peer message.
    Timeout,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(e) => write!(f, "sync network error: {e}"),
            Self::Db(e) => write!(f, "sync database error: {e}"),
            Self::Fs(e) => write!(f, "sync filesystem error: {e}"),
            Self::Io(e) => write!(f, "sync I/O error: {e}"),
            Self::HashMismatch(name) => write!(f, "SHA-256 mismatch pulling '{name}'"),
            Self::RemoteError(msg) => write!(f, "remote peer error: {msg}"),
            Self::Timeout => f.write_str("timed out waiting for peer response"),
        }
    }
}

impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Net(e) => Some(e),
            Self::Db(e) => Some(e),
            Self::Fs(e) => Some(e),
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<NetError> for EngineError {
    fn from(e: NetError) -> Self {
        Self::Net(e)
    }
}

impl From<DbError> for EngineError {
    fn from(e: DbError) -> Self {
        Self::Db(e)
    }
}

impl From<FsError> for EngineError {
    fn from(e: FsError) -> Self {
        Self::Fs(e)
    }
}

impl From<io::Error> for EngineError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
