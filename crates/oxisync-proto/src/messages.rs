//! Syncthing BEP v1.0/v2.0 protocol message definitions and Protobuf codecs.

use crate::ProtoError;
use crate::wire::{Reader, Writer};

/// Pre-authentication `Hello` message exchanged immediately after TLS handshake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hello {
    /// Human-readable device name (`field 1`).
    pub device_name: String,
    /// Client software name (`field 2`, e.g. `"oxisync"`).
    pub client_name: String,
    /// Client software version (`field 3`, e.g. `"v0.1.0"`).
    pub client_version: String,
}

impl Hello {
    /// Encodes this `Hello` message into Protobuf bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.device_name);
        w.write_string(2, &self.client_name);
        w.write_string(3, &self.client_version);
        w.into_bytes()
    }

    /// Decodes a `Hello` message from Protobuf bytes.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on malformed wire data.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut out = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => out.device_name = r.read_string(wt)?,
                2 => out.client_name = r.read_string(wt)?,
                3 => out.client_version = r.read_string(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(out)
    }
}

/// BEP post-authentication frame message type (`bep.proto` `enum MessageType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum MessageType {
    /// Folder/device topology announcement.
    ClusterConfig = 0,
    /// Full folder file index.
    Index = 1,
    /// Incremental folder file index update.
    IndexUpdate = 2,
    /// Data block request.
    Request = 3,
    /// Data block response.
    Response = 4,
    /// Partial download progress update.
    DownloadProgress = 5,
    /// Keep-alive ping.
    Ping = 6,
    /// Graceful connection close notification.
    Close = 7,
}

impl MessageType {
    fn from_i32(v: i32) -> Result<Self, ProtoError> {
        match v {
            0 => Ok(Self::ClusterConfig),
            1 => Ok(Self::Index),
            2 => Ok(Self::IndexUpdate),
            3 => Ok(Self::Request),
            4 => Ok(Self::Response),
            5 => Ok(Self::DownloadProgress),
            6 => Ok(Self::Ping),
            7 => Ok(Self::Close),
            _ => Err(ProtoError::InvalidEnumValue {
                name: "MessageType",
                value: v,
            }),
        }
    }
}

/// BEP frame payload compression (`bep.proto` `enum MessageCompression`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum MessageCompression {
    /// Uncompressed protobuf payload.
    #[default]
    None = 0,
    /// 4-byte BE uncompressed length prefix followed by raw LZ4 block.
    Lz4 = 1,
}

impl MessageCompression {
    fn from_i32(v: i32) -> Result<Self, ProtoError> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Lz4),
            _ => Err(ProtoError::InvalidEnumValue {
                name: "MessageCompression",
                value: v,
            }),
        }
    }
}

/// Post-authentication BEP frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Type of the payload message (`field 1`).
    pub msg_type: MessageType,
    /// Compression applied to the payload (`field 2`).
    pub compression: MessageCompression,
}

impl Header {
    /// Encodes this header into Protobuf bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_i32(1, self.msg_type as i32);
        w.write_i32(2, self.compression as i32);
        w.into_bytes()
    }

    /// Decodes a header from Protobuf bytes.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on malformed data or unknown enum values.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut msg_type = MessageType::ClusterConfig;
        let mut compression = MessageCompression::None;
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => msg_type = MessageType::from_i32(r.read_i32(wt)?)?,
                2 => compression = MessageCompression::from_i32(r.read_i32(wt)?)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(Self {
            msg_type,
            compression,
        })
    }
}

/// Compression preference announced per device inside `ClusterConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum Compression {
    /// Compress metadata messages only.
    #[default]
    Metadata = 0,
    /// Never compress.
    Never = 1,
    /// Compress all messages.
    Always = 2,
}

/// Device entry inside a [`Folder`] in [`ClusterConfig`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Device {
    /// Raw 32-byte SHA-256 Device ID (`field 1`).
    pub id: Vec<u8>,
    /// Friendly name (`field 2`).
    pub name: String,
    /// Advertised addresses (`field 3`).
    pub addresses: Vec<String>,
    /// Compression preference (`field 4`).
    pub compression: Compression,
    /// Expected TLS cert CN (`field 5`).
    pub cert_name: String,
    /// Highest known sequence number (`field 6`).
    pub max_sequence: i64,
    /// Introducer flag (`field 7`).
    pub introducer: bool,
    /// Unique index ID (`field 8`).
    pub index_id: u64,
    /// Skip introducer removals (`field 9`).
    pub skip_introduction_removals: bool,
    /// Token verifying shared encryption password (`field 10`).
    pub encryption_password_token: Vec<u8>,
}

impl Device {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_bytes(1, &self.id);
        w.write_string(2, &self.name);
        for addr in &self.addresses {
            w.write_string(3, addr);
        }
        w.write_i32(4, self.compression as i32);
        w.write_string(5, &self.cert_name);
        w.write_i64(6, self.max_sequence);
        w.write_bool(7, self.introducer);
        w.write_u64(8, self.index_id);
        w.write_bool(9, self.skip_introduction_removals);
        w.write_bytes(10, &self.encryption_password_token);
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut d = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => d.id = r.read_bytes(wt)?.to_vec(),
                2 => d.name = r.read_string(wt)?,
                3 => d.addresses.push(r.read_string(wt)?),
                4 => {
                    d.compression = match r.read_i32(wt)? {
                        0 => Compression::Metadata,
                        1 => Compression::Never,
                        2 => Compression::Always,
                        v => {
                            return Err(ProtoError::InvalidEnumValue {
                                name: "Compression",
                                value: v,
                            });
                        }
                    };
                }
                5 => d.cert_name = r.read_string(wt)?,
                6 => d.max_sequence = r.read_i64(wt)?,
                7 => d.introducer = r.read_bool(wt)?,
                8 => d.index_id = r.read_u64(wt)?,
                9 => d.skip_introduction_removals = r.read_bool(wt)?,
                10 => d.encryption_password_token = r.read_bytes(wt)?.to_vec(),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(d)
    }
}

/// Shared folder entry inside [`ClusterConfig`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    /// Stable folder ID (`field 1`).
    pub id: String,
    /// Human-readable label (`field 2`).
    pub label: String,
    /// Legacy read-only flag (`field 3`).
    pub read_only: bool,
    /// Ignore permissions flag (`field 4`).
    pub ignore_permissions: bool,
    /// Ignore delete flag (`field 5`).
    pub ignore_delete: bool,
    /// Disable temporary indexes flag (`field 6`).
    pub disable_temp_indexes: bool,
    /// Paused flag (`field 7`).
    pub paused: bool,
    /// Devices participating in this folder (`field 16`).
    pub devices: Vec<Device>,
}

impl Folder {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.id);
        w.write_string(2, &self.label);
        w.write_bool(3, self.read_only);
        w.write_bool(4, self.ignore_permissions);
        w.write_bool(5, self.ignore_delete);
        w.write_bool(6, self.disable_temp_indexes);
        w.write_bool(7, self.paused);
        for dev in &self.devices {
            w.write_message(16, &dev.encode());
        }
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut f = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => f.id = r.read_string(wt)?,
                2 => f.label = r.read_string(wt)?,
                3 => f.read_only = r.read_bool(wt)?,
                4 => f.ignore_permissions = r.read_bool(wt)?,
                5 => f.ignore_delete = r.read_bool(wt)?,
                6 => f.disable_temp_indexes = r.read_bool(wt)?,
                7 => f.paused = r.read_bool(wt)?,
                16 => f
                    .devices
                    .push(Device::decode(r.read_bytes(wt)?, r.depth())?),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(f)
    }
}

/// First post-authentication BEP message announcing shared folders and peers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClusterConfig {
    /// Shared folders (`field 1`).
    pub folders: Vec<Folder>,
    /// True on secondary multi-connection channels (BEP v2, `field 2`).
    pub secondary: bool,
}

impl ClusterConfig {
    /// Encodes this message into Protobuf bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        for folder in &self.folders {
            w.write_message(1, &folder.encode());
        }
        w.write_bool(2, self.secondary);
        w.into_bytes()
    }

    /// Decodes a `ClusterConfig` message.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on malformed wire data.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut cc = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => cc
                    .folders
                    .push(Folder::decode(r.read_bytes(wt)?, r.depth())?),
                2 => cc.secondary = r.read_bool(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(cc)
    }
}

/// Filesystem entry type in [`FileInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum FileInfoType {
    /// Regular file.
    #[default]
    File = 0,
    /// Directory.
    Directory = 1,
    /// Symbolic link.
    Symlink = 4,
}

/// Single version vector counter (`(short_device_id, value)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counter {
    /// Short 64-bit device identifier (`field 1`).
    pub id: u64,
    /// Logical clock counter (`field 2`).
    pub value: u64,
}

impl Counter {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_u64(1, self.id);
        w.write_u64(2, self.value);
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut c = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => c.id = r.read_u64(wt)?,
                2 => c.value = r.read_u64(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(c)
    }
}

/// Version vector used by Syncthing conflict resolution.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vector {
    /// Logical counters (`field 1`).
    pub counters: Vec<Counter>,
}

impl Vector {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        for c in &self.counters {
            w.write_message(1, &c.encode());
        }
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut v = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => v
                    .counters
                    .push(Counter::decode(r.read_bytes(wt)?, r.depth())?),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(v)
    }
}

/// Metadata for a single file block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BlockInfo {
    /// Byte offset inside the file (`field 1`).
    pub offset: i64,
    /// Block byte length (`field 2`).
    pub size: i32,
    /// SHA-256 hash of the block (`field 3`).
    pub hash: Vec<u8>,
    /// Legacy weak rolling hash (`field 4`).
    pub weak_hash: u32,
}

impl BlockInfo {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_i64(1, self.offset);
        w.write_i32(2, self.size);
        w.write_bytes(3, &self.hash);
        w.write_u32(4, self.weak_hash);
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut b = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => b.offset = r.read_i64(wt)?,
                2 => b.size = r.read_i32(wt)?,
                3 => b.hash = r.read_bytes(wt)?.to_vec(),
                4 => b.weak_hash = r.read_u32(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(b)
    }
}

/// Metadata record for a file, directory, or symlink in an index message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileInfo {
    /// Folder-relative path with `/` separators (`field 1`).
    pub name: String,
    /// Entry kind (`field 2`).
    pub file_type: FileInfoType,
    /// File size in bytes (`field 3`).
    pub size: i64,
    /// POSIX permission bits (`field 4`).
    pub permissions: u32,
    /// Modification time, Unix seconds (`field 5`).
    pub modified_s: i64,
    /// Deletion marker (`field 6`).
    pub deleted: bool,
    /// Invalid/ignored marker (`field 7`).
    pub invalid: bool,
    /// True if permissions are not tracked (`field 8`).
    pub no_permissions: bool,
    /// Version vector (`field 9`).
    pub version: Vector,
    /// Monotonic local sequence number (`field 10`).
    pub sequence: i64,
    /// Modification time nanoseconds (`field 11`).
    pub modified_ns: i32,
    /// Short device ID of last modifier (`field 12`).
    pub modified_by: u64,
    /// Block size used for chunking (`field 13`).
    pub block_size: i32,
    /// Content blocks (`field 16`).
    pub blocks: Vec<BlockInfo>,
    /// Symlink target (`field 17`).
    pub symlink_target: String,
    /// Encrypted metadata blob for `ReceiveEncrypted` (`field 19`).
    pub encrypted: Vec<u8>,
}

impl FileInfo {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.name);
        w.write_i32(2, self.file_type as i32);
        w.write_i64(3, self.size);
        w.write_u32(4, self.permissions);
        w.write_i64(5, self.modified_s);
        w.write_bool(6, self.deleted);
        w.write_bool(7, self.invalid);
        w.write_bool(8, self.no_permissions);
        if !self.version.counters.is_empty() {
            w.write_message(9, &self.version.encode());
        }
        w.write_i64(10, self.sequence);
        w.write_i32(11, self.modified_ns);
        w.write_u64(12, self.modified_by);
        w.write_i32(13, self.block_size);
        for blk in &self.blocks {
            w.write_message(16, &blk.encode());
        }
        w.write_string(17, &self.symlink_target);
        w.write_bytes(19, &self.encrypted);
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut f = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => f.name = r.read_string(wt)?,
                2 => {
                    f.file_type = match r.read_i32(wt)? {
                        0 => FileInfoType::File,
                        1 => FileInfoType::Directory,
                        4 => FileInfoType::Symlink,
                        v => {
                            return Err(ProtoError::InvalidEnumValue {
                                name: "FileInfoType",
                                value: v,
                            });
                        }
                    };
                }
                3 => f.size = r.read_i64(wt)?,
                4 => f.permissions = r.read_u32(wt)?,
                5 => f.modified_s = r.read_i64(wt)?,
                6 => f.deleted = r.read_bool(wt)?,
                7 => f.invalid = r.read_bool(wt)?,
                8 => f.no_permissions = r.read_bool(wt)?,
                9 => f.version = Vector::decode(r.read_bytes(wt)?, r.depth())?,
                10 => f.sequence = r.read_i64(wt)?,
                11 => f.modified_ns = r.read_i32(wt)?,
                12 => f.modified_by = r.read_u64(wt)?,
                13 => f.block_size = r.read_i32(wt)?,
                16 => f
                    .blocks
                    .push(BlockInfo::decode(r.read_bytes(wt)?, r.depth())?),
                17 => f.symlink_target = r.read_string(wt)?,
                19 => f.encrypted = r.read_bytes(wt)?.to_vec(),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(f)
    }
}

/// Full or incremental folder index message (`Index` / `IndexUpdate`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Index {
    /// Folder ID (`field 1`).
    pub folder: String,
    /// File entries (`field 2`).
    pub files: Vec<FileInfo>,
}

impl Index {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.folder);
        for file in &self.files {
            w.write_message(2, &file.encode());
        }
        w.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut idx = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => idx.folder = r.read_string(wt)?,
                2 => idx
                    .files
                    .push(FileInfo::decode(r.read_bytes(wt)?, r.depth())?),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(idx)
    }
}

/// Request for a single file block from a peer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// Correlation ID (`field 1`).
    pub id: i32,
    /// Folder ID (`field 2`).
    pub folder: String,
    /// Relative file path (`field 3`).
    pub name: String,
    /// Byte offset (`field 4`).
    pub offset: i64,
    /// Requested block size in bytes (`field 5`).
    pub size: i32,
    /// Expected SHA-256 hash (`field 6`).
    pub hash: Vec<u8>,
    /// Pull from temporary in-progress file (`field 7`).
    pub from_temporary: bool,
}

impl Request {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_i32(1, self.id);
        w.write_string(2, &self.folder);
        w.write_string(3, &self.name);
        w.write_i64(4, self.offset);
        w.write_i32(5, self.size);
        w.write_bytes(6, &self.hash);
        w.write_bool(7, self.from_temporary);
        w.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut req = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => req.id = r.read_i32(wt)?,
                2 => req.folder = r.read_string(wt)?,
                3 => req.name = r.read_string(wt)?,
                4 => req.offset = r.read_i64(wt)?,
                5 => req.size = r.read_i32(wt)?,
                6 => req.hash = r.read_bytes(wt)?.to_vec(),
                7 => req.from_temporary = r.read_bool(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(req)
    }
}

/// Error code returned in a [`Response`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum ErrorCode {
    /// Block returned successfully.
    #[default]
    NoError = 0,
    /// Unspecified error.
    Generic = 1,
    /// Requested file does not exist.
    NoSuchFile = 2,
    /// Requested file is invalid/ignored.
    InvalidFile = 3,
}

/// Response to a [`Request`] message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    /// Correlation ID matching [`Request::id`] (`field 1`).
    pub id: i32,
    /// Raw block data (`field 2`).
    pub data: Vec<u8>,
    /// Status code (`field 3`).
    pub code: ErrorCode,
}

impl Response {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_i32(1, self.id);
        w.write_bytes(2, &self.data);
        w.write_i32(3, self.code as i32);
        w.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut resp = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => resp.id = r.read_i32(wt)?,
                2 => resp.data = r.read_bytes(wt)?.to_vec(),
                3 => {
                    resp.code = match r.read_i32(wt)? {
                        0 => ErrorCode::NoError,
                        1 => ErrorCode::Generic,
                        2 => ErrorCode::NoSuchFile,
                        3 => ErrorCode::InvalidFile,
                        v => {
                            return Err(ProtoError::InvalidEnumValue {
                                name: "ErrorCode",
                                value: v,
                            });
                        }
                    };
                }
                _ => r.skip_field(wt)?,
            }
        }
        Ok(resp)
    }
}

/// Type of update in [`FileDownloadProgressUpdate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum FileDownloadProgressUpdateType {
    /// Append newly downloaded block indexes.
    #[default]
    Append = 0,
    /// Forget temporary download state for this file.
    Forget = 1,
}

/// Per-file download progress entry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileDownloadProgressUpdate {
    /// Append or forget (`field 1`).
    pub update_type: FileDownloadProgressUpdateType,
    /// Folder-relative path (`field 2`).
    pub name: String,
    /// File version vector (`field 3`).
    pub version: Vector,
    /// Newly available block indexes (`field 4`).
    pub block_indexes: Vec<i32>,
}

impl FileDownloadProgressUpdate {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_i32(1, self.update_type as i32);
        w.write_string(2, &self.name);
        if !self.version.counters.is_empty() {
            w.write_message(3, &self.version.encode());
        }
        if !self.block_indexes.is_empty() {
            let mut packed = Writer::new();
            for &idx in &self.block_indexes {
                packed.write_raw_i32(idx);
            }
            w.write_bytes(4, &packed.into_bytes());
        }
        w.into_bytes()
    }

    fn decode(bytes: &[u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let mut r = Reader::nested(bytes, parent_depth)?;
        let mut u = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => {
                    u.update_type = match r.read_i32(wt)? {
                        0 => FileDownloadProgressUpdateType::Append,
                        1 => FileDownloadProgressUpdateType::Forget,
                        v => {
                            return Err(ProtoError::InvalidEnumValue {
                                name: "FileDownloadProgressUpdateType",
                                value: v,
                            });
                        }
                    };
                }
                2 => u.name = r.read_string(wt)?,
                3 => u.version = Vector::decode(r.read_bytes(wt)?, r.depth())?,
                4 => {
                    if wt == 2 {
                        let mut packed = Reader::nested(r.read_bytes(wt)?, r.depth())?;
                        while !packed.is_empty() {
                            u.block_indexes.push(packed.read_varint()? as i32);
                        }
                    } else {
                        u.block_indexes.push(r.read_i32(wt)?);
                    }
                }
                _ => r.skip_field(wt)?,
            }
        }
        Ok(u)
    }
}

/// Partial download progress notification for a folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadProgress {
    /// Folder ID (`field 1`).
    pub folder: String,
    /// Per-file updates (`field 2`).
    pub updates: Vec<FileDownloadProgressUpdate>,
}

impl DownloadProgress {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.folder);
        for upd in &self.updates {
            w.write_message(2, &upd.encode());
        }
        w.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut dp = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => dp.folder = r.read_string(wt)?,
                2 => dp.updates.push(FileDownloadProgressUpdate::decode(
                    r.read_bytes(wt)?,
                    r.depth(),
                )?),
                _ => r.skip_field(wt)?,
            }
        }
        Ok(dp)
    }
}

/// Graceful connection teardown message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Close {
    /// Human-readable disconnect reason (`field 1`).
    pub reason: String,
}

impl Close {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_string(1, &self.reason);
        w.into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut r = Reader::new(bytes);
        let mut c = Self::default();
        while let Some((field, wt)) = r.read_tag()? {
            match field {
                1 => c.reason = r.read_string(wt)?,
                _ => r.skip_field(wt)?,
            }
        }
        Ok(c)
    }
}

/// All post-authentication BEP messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BepMessage {
    /// Topology and folder announcement.
    ClusterConfig(ClusterConfig),
    /// Full folder index.
    Index(Index),
    /// Incremental folder index update.
    IndexUpdate(Index),
    /// Block data request.
    Request(Request),
    /// Block data response.
    Response(Response),
    /// Partial download progress.
    DownloadProgress(DownloadProgress),
    /// Keep-alive ping.
    Ping,
    /// Graceful close notification.
    Close(Close),
}

impl BepMessage {
    /// Returns the corresponding [`MessageType`] header tag.
    #[must_use]
    pub const fn message_type(&self) -> MessageType {
        match self {
            Self::ClusterConfig(_) => MessageType::ClusterConfig,
            Self::Index(_) => MessageType::Index,
            Self::IndexUpdate(_) => MessageType::IndexUpdate,
            Self::Request(_) => MessageType::Request,
            Self::Response(_) => MessageType::Response,
            Self::DownloadProgress(_) => MessageType::DownloadProgress,
            Self::Ping => MessageType::Ping,
            Self::Close(_) => MessageType::Close,
        }
    }

    /// Encodes the payload body (without BEP frame header).
    #[must_use]
    pub fn encode_payload(&self) -> Vec<u8> {
        match self {
            Self::ClusterConfig(m) => m.encode(),
            Self::Index(m) | Self::IndexUpdate(m) => m.encode(),
            Self::Request(m) => m.encode(),
            Self::Response(m) => m.encode(),
            Self::DownloadProgress(m) => m.encode(),
            Self::Ping => Vec::new(),
            Self::Close(m) => m.encode(),
        }
    }

    /// Decodes a payload body according to `msg_type`.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on malformed protobuf payload.
    pub fn decode_payload(msg_type: MessageType, payload: &[u8]) -> Result<Self, ProtoError> {
        match msg_type {
            MessageType::ClusterConfig => Ok(Self::ClusterConfig(ClusterConfig::decode(payload)?)),
            MessageType::Index => Ok(Self::Index(Index::decode(payload)?)),
            MessageType::IndexUpdate => Ok(Self::IndexUpdate(Index::decode(payload)?)),
            MessageType::Request => Ok(Self::Request(Request::decode(payload)?)),
            MessageType::Response => Ok(Self::Response(Response::decode(payload)?)),
            MessageType::DownloadProgress => {
                Ok(Self::DownloadProgress(DownloadProgress::decode(payload)?))
            }
            MessageType::Ping => Ok(Self::Ping),
            MessageType::Close => Ok(Self::Close(Close::decode(payload)?)),
        }
    }
}
