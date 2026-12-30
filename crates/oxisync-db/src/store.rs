//! SQLite metadata index store (Syncthing v2.0 compatible architecture).

use std::path::Path;

use oxisync_identity::DeviceId;
use oxisync_proto::{BepMessage, FileInfo, Index, MessageType};
use rusqlite::{Connection, OptionalExtension, params};

use crate::DbError;

/// Current SQLite metadata schema version.
pub const SCHEMA_VERSION: i64 = 1;

/// Summary counts for a single synchronized folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FolderCounts {
    /// Total non-deleted entries stored across devices.
    pub live_files: i64,
    /// Total deleted tombstone entries.
    pub deleted_files: i64,
    /// Sum of sizes of live entries in bytes.
    pub live_bytes: i64,
}

/// Persistent SQLite metadata index backing folders, devices, and `FileInfo` entries.
pub struct MetadataStore {
    conn: Connection,
}

impl std::fmt::Debug for MetadataStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetadataStore").finish_non_exhaustive()
    }
}

impl MetadataStore {
    /// Opens or creates a SQLite metadata database at `path` (enables WAL mode).
    ///
    /// # Errors
    /// Returns [`DbError`] if opening or schema initialization fails.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let conn = Connection::open(path)?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    /// Creates an ephemeral in-memory SQLite metadata database (ideal for tests).
    ///
    /// # Errors
    /// Returns [`DbError`] if initialization fails.
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), DbError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS folders (
                id TEXT PRIMARY KEY,
                index_id INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS devices (
                id BLOB PRIMARY KEY,
                canonical_id TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS files (
                folder_id TEXT NOT NULL,
                device_id BLOB NOT NULL,
                name TEXT NOT NULL,
                sequence INTEGER NOT NULL,
                size INTEGER NOT NULL,
                modified_s INTEGER NOT NULL,
                deleted INTEGER NOT NULL,
                invalid INTEGER NOT NULL,
                deleted_at_s INTEGER,
                payload BLOB NOT NULL,
                PRIMARY KEY (folder_id, device_id, name)
            );
            CREATE INDEX IF NOT EXISTS idx_files_global
                ON files (folder_id, name);
            CREATE INDEX IF NOT EXISTS idx_files_sequence
                ON files (folder_id, device_id, sequence);
            CREATE INDEX IF NOT EXISTS idx_files_deleted_at
                ON files (deleted, deleted_at_s);",
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('schema_version', ?1)",
            params![SCHEMA_VERSION],
        )?;
        Ok(())
    }

    /// Ensures a folder record exists.
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn ensure_folder(&self, folder_id: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO folders (id, index_id) VALUES (?1, 0)",
            params![folder_id],
        )?;
        Ok(())
    }

    /// Ensures a device record exists.
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn ensure_device(&self, device_id: DeviceId) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO devices (id, canonical_id) VALUES (?1, ?2)",
            params![
                device_id.as_bytes().as_slice(),
                device_id.to_canonical_string()
            ],
        )?;
        Ok(())
    }

    /// Inserts or updates a single [`FileInfo`] record for `(folder_id, device_id)`.
    ///
    /// # Errors
    /// Returns [`DbError`] on serialization or SQLite failure.
    pub fn upsert_file(
        &self,
        folder_id: &str,
        device_id: DeviceId,
        info: &FileInfo,
        now_unix_s: i64,
    ) -> Result<(), DbError> {
        self.ensure_folder(folder_id)?;
        self.ensure_device(device_id)?;
        let payload = encode_file_info(info);
        let deleted_at_s: Option<i64> = info.deleted.then_some(now_unix_s);
        self.conn.execute(
            "INSERT INTO files (
                folder_id, device_id, name, sequence, size, modified_s,
                deleted, invalid, deleted_at_s, payload
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT (folder_id, device_id, name) DO UPDATE SET
                sequence = excluded.sequence,
                size = excluded.size,
                modified_s = excluded.modified_s,
                deleted = excluded.deleted,
                invalid = excluded.invalid,
                deleted_at_s = excluded.deleted_at_s,
                payload = excluded.payload",
            params![
                folder_id,
                device_id.as_bytes().as_slice(),
                info.name,
                info.sequence,
                info.size,
                info.modified_s,
                i64::from(info.deleted),
                i64::from(info.invalid),
                deleted_at_s,
                payload,
            ],
        )?;
        Ok(())
    }

    /// Inserts/updates a batch of files inside a single SQLite transaction.
    ///
    /// # Errors
    /// Returns [`DbError`] if any insert fails (transaction is rolled back).
    pub fn upsert_batch(
        &mut self,
        folder_id: &str,
        device_id: DeviceId,
        files: &[FileInfo],
        now_unix_s: i64,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO folders (id, index_id) VALUES (?1, 0)",
            params![folder_id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO devices (id, canonical_id) VALUES (?1, ?2)",
            params![
                device_id.as_bytes().as_slice(),
                device_id.to_canonical_string()
            ],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO files (
                    folder_id, device_id, name, sequence, size, modified_s,
                    deleted, invalid, deleted_at_s, payload
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT (folder_id, device_id, name) DO UPDATE SET
                    sequence = excluded.sequence,
                    size = excluded.size,
                    modified_s = excluded.modified_s,
                    deleted = excluded.deleted,
                    invalid = excluded.invalid,
                    deleted_at_s = excluded.deleted_at_s,
                    payload = excluded.payload",
            )?;
            for info in files {
                let payload = encode_file_info(info);
                let deleted_at_s: Option<i64> = info.deleted.then_some(now_unix_s);
                stmt.execute(params![
                    folder_id,
                    device_id.as_bytes().as_slice(),
                    info.name,
                    info.sequence,
                    info.size,
                    info.modified_s,
                    i64::from(info.deleted),
                    i64::from(info.invalid),
                    deleted_at_s,
                    payload,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Retrieves a single file entry for `(folder_id, device_id, name)`.
    ///
    /// # Errors
    /// Returns [`DbError`] on SQLite or protobuf decoding error.
    pub fn get_file(
        &self,
        folder_id: &str,
        device_id: DeviceId,
        name: &str,
    ) -> Result<Option<FileInfo>, DbError> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT payload FROM files
                 WHERE folder_id = ?1 AND device_id = ?2 AND name = ?3",
                params![folder_id, device_id.as_bytes().as_slice(), name],
                |row| row.get(0),
            )
            .optional()?;
        match blob {
            Some(bytes) => Ok(Some(decode_file_info(&bytes)?)),
            None => Ok(None),
        }
    }

    /// Returns all files for `(folder_id, device_id)` ordered by path.
    ///
    /// # Errors
    /// Returns [`DbError`] on SQLite or decoding error.
    pub fn list_folder_files(
        &self,
        folder_id: &str,
        device_id: DeviceId,
    ) -> Result<Vec<FileInfo>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT payload FROM files
             WHERE folder_id = ?1 AND device_id = ?2
             ORDER BY name ASC",
        )?;
        let rows = stmt.query_map(params![folder_id, device_id.as_bytes().as_slice()], |row| {
            row.get::<_, Vec<u8>>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(decode_file_info(&row?)?);
        }
        Ok(out)
    }

    /// Returns files with `sequence > since_seq` ordered by ascending sequence number.
    ///
    /// # Errors
    /// Returns [`DbError`] on SQLite or decoding error.
    pub fn files_since_sequence(
        &self,
        folder_id: &str,
        device_id: DeviceId,
        since_seq: i64,
    ) -> Result<Vec<FileInfo>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT payload FROM files
             WHERE folder_id = ?1 AND device_id = ?2 AND sequence > ?3
             ORDER BY sequence ASC",
        )?;
        let rows = stmt.query_map(
            params![folder_id, device_id.as_bytes().as_slice(), since_seq],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(decode_file_info(&row?)?);
        }
        Ok(out)
    }

    /// Returns all device versions stored for `(folder_id, name)`.
    ///
    /// # Errors
    /// Returns [`DbError`] on SQLite or decoding error.
    pub fn global_versions(
        &self,
        folder_id: &str,
        name: &str,
    ) -> Result<Vec<(DeviceId, FileInfo)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT device_id, payload FROM files
             WHERE folder_id = ?1 AND name = ?2",
        )?;
        let rows = stmt.query_map(params![folder_id, name], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id_vec, payload) = row?;
            if id_vec.len() != 32 {
                continue;
            }
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&id_vec);
            out.push((DeviceId::from_bytes(arr), decode_file_info(&payload)?));
        }
        Ok(out)
    }

    /// Returns aggregate counts for `folder_id`.
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn folder_counts(&self, folder_id: &str) -> Result<FolderCounts, DbError> {
        let (live_files, deleted_files, live_bytes) = self.conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN deleted = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted = 1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted = 0 THEN size ELSE 0 END), 0)
             FROM files WHERE folder_id = ?1",
            params![folder_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok(FolderCounts {
            live_files,
            deleted_files,
            live_bytes,
        })
    }

    /// Deletes tombstone entries older than `cutoff_unix_s` (Syncthing v2.0 retention policy).
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn prune_deleted_older_than(&self, cutoff_unix_s: i64) -> Result<usize, DbError> {
        let removed = self.conn.execute(
            "DELETE FROM files WHERE deleted = 1 AND deleted_at_s IS NOT NULL AND deleted_at_s < ?1",
            params![cutoff_unix_s],
        )?;
        Ok(removed)
    }

    /// Returns all known folder IDs.
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn folder_ids(&self) -> Result<Vec<String>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM folders ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Returns all known device IDs.
    ///
    /// # Errors
    /// Returns [`DbError::Sqlite`] on database failure.
    pub fn device_ids(&self) -> Result<Vec<DeviceId>, DbError> {
        let mut stmt = self.conn.prepare("SELECT id FROM devices")?;
        let rows = stmt.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for row in rows {
            let v = row?;
            if v.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&v);
                out.push(DeviceId::from_bytes(arr));
            }
        }
        Ok(out)
    }
}

/// Serializes a single [`FileInfo`] using `oxisync-proto`'s canonical BEP protobuf layout.
#[must_use]
pub fn encode_file_info(info: &FileInfo) -> Vec<u8> {
    BepMessage::Index(Index {
        folder: String::new(),
        files: vec![info.clone()],
    })
    .encode_payload()
}

/// Deserializes a single [`FileInfo`] encoded via [`encode_file_info`].
///
/// # Errors
/// Returns [`DbError::Proto`] if the payload is malformed.
pub fn decode_file_info(bytes: &[u8]) -> Result<FileInfo, DbError> {
    match BepMessage::decode_payload(MessageType::Index, bytes)? {
        BepMessage::Index(mut idx) => idx
            .files
            .pop()
            .ok_or_else(|| DbError::CorruptLevelDb("missing FileInfo in payload".to_owned())),
        _ => Err(DbError::CorruptLevelDb(
            "unexpected message variant decoding FileInfo".to_owned(),
        )),
    }
}
