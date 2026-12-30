//! SQLite metadata index (Syncthing v2.0 compatible) and read-only LevelDB-to-SQLite migrator.

#![forbid(unsafe_code)]

pub mod leveldb;
pub mod snappy;
mod store;

use std::fmt;
use std::io;

use oxisync_proto::ProtoError;

pub use leveldb::{
    MigrationReport, VersionedValue, import_syncthing_kv, migrate_leveldb_dir, read_sstable,
};
pub use store::{FolderCounts, MetadataStore, SCHEMA_VERSION, decode_file_info, encode_file_info};

/// Errors produced by SQLite storage or read-only LevelDB migration.
#[derive(Debug)]
pub enum DbError {
    /// SQLite engine error.
    Sqlite(rusqlite::Error),
    /// Protobuf encoding/decoding error.
    Proto(ProtoError),
    /// Corrupt or unsupported LevelDB structure.
    CorruptLevelDb(String),
    /// Filesystem I/O error.
    Io(io::Error),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "SQLite error: {err}"),
            Self::Proto(err) => write!(f, "DB protobuf error: {err}"),
            Self::CorruptLevelDb(msg) => write!(f, "corrupt LevelDB data: {msg}"),
            Self::Io(err) => write!(f, "DB I/O error: {err}"),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(err) => Some(err),
            Self::Proto(err) => Some(err),
            Self::Io(err) => Some(err),
            Self::CorruptLevelDb(_) => None,
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl From<ProtoError> for DbError {
    fn from(err: ProtoError) -> Self {
        Self::Proto(err)
    }
}

impl From<io::Error> for DbError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
