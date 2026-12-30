//! Sans-I/O Block Exchange Protocol (BEP v1.0/v2.0) framing, protobuf messages,
//! LZ4 compression, and session state machine.

#![forbid(unsafe_code)]

mod frame;
mod messages;
mod session;
pub mod wire;

use std::fmt;

pub use frame::{
    HELLO_MAGIC, MAX_HEADER_SIZE, MAX_MESSAGE_SIZE, decode_hello, decode_message, encode_hello,
    encode_message,
};
pub use messages::{
    BepMessage, BlockInfo, Close, ClusterConfig, Compression, Counter, Device, DownloadProgress,
    ErrorCode, FileDownloadProgressUpdate, FileDownloadProgressUpdateType, FileInfo, FileInfoType,
    Folder, Header, Hello, Index, MessageCompression, MessageType, Request, Response, Vector,
};
pub use session::{BepSession, SessionState};

/// Errors produced by BEP framing, protobuf decoding, LZ4 compression, or session transitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// Pre-auth `Hello` magic prefix did not match [`HELLO_MAGIC`].
    InvalidHelloMagic(u32),
    /// Frame header or payload exceeded its configured maximum size.
    MessageTooLarge {
        /// Actual or declared byte length.
        len: usize,
        /// Configured upper bound.
        max: usize,
    },
    /// Embedded protobuf nesting exceeded [`wire::MAX_NESTING_DEPTH`].
    NestingTooDeep,
    /// Malformed protobuf wire encoding.
    InvalidProtobuf(&'static str),
    /// Unknown integer value for a BEP enum.
    InvalidEnumValue {
        /// Enum type name.
        name: &'static str,
        /// Wire integer value.
        value: i32,
    },
    /// LZ4 decompression failed or output size mismatched.
    DecompressionFailed(String),
    /// Received a message that is illegal in the current [`SessionState`].
    UnexpectedState(&'static str),
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHelloMagic(m) => {
                write!(
                    f,
                    "invalid BEP Hello magic: 0x{m:08x} (expected 0x{HELLO_MAGIC:08x})"
                )
            }
            Self::MessageTooLarge { len, max } => {
                write!(f, "BEP message too large: {len} bytes (max {max})")
            }
            Self::NestingTooDeep => f.write_str("protobuf message nesting depth exceeded"),
            Self::InvalidProtobuf(msg) => write!(f, "invalid protobuf wire data: {msg}"),
            Self::InvalidEnumValue { name, value } => {
                write!(f, "unknown enum value {value} for {name}")
            }
            Self::DecompressionFailed(msg) => write!(f, "LZ4 decompression failed: {msg}"),
            Self::UnexpectedState(msg) => write!(f, "unexpected BEP session state: {msg}"),
        }
    }
}

impl std::error::Error for ProtoError {}
