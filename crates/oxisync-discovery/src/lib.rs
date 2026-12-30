//! Local LAN discovery (UDP 21027 / IPv6 `ff12::8384`) and global HTTPS discovery codec.

#![forbid(unsafe_code)]

mod global;
mod local;

use std::fmt;
use std::io;

use oxisync_proto::ProtoError;

pub use global::{
    DEFAULT_GLOBAL_DISCOVERY_URL, build_lookup_url, decode_lookup_json, encode_announce_json,
};
pub use local::{
    Announce, CachedPeer, DiscoveryCache, LOCAL_DISCOVERY_MAGIC, LOCAL_DISCOVERY_MULTICAST_V6,
    LOCAL_DISCOVERY_PORT, MAX_ANNOUNCE_SIZE, decode_announce, encode_announce, recv_announce,
    send_announce,
};

/// Errors produced by local or global discovery codecs and UDP helpers.
#[derive(Debug)]
pub enum DiscoveryError {
    /// Datagram exceeded [`MAX_ANNOUNCE_SIZE`].
    PacketTooLarge(usize),
    /// Invalid or truncated discovery packet.
    InvalidPacket(&'static str),
    /// Magic prefix did not match [`LOCAL_DISCOVERY_MAGIC`].
    InvalidMagic(u32),
    /// Missing or non-32-byte Device ID field.
    InvalidDeviceId,
    /// Invalid global discovery endpoint URL.
    InvalidUrl(String),
    /// Invalid global discovery JSON payload.
    InvalidJson(&'static str),
    /// Protobuf wire decoding error.
    Proto(ProtoError),
    /// Underlying UDP I/O error.
    Io(io::Error),
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PacketTooLarge(n) => write!(f, "discovery packet too large: {n} bytes"),
            Self::InvalidPacket(msg) => write!(f, "invalid discovery packet: {msg}"),
            Self::InvalidMagic(m) => write!(f, "invalid discovery magic: 0x{m:08x}"),
            Self::InvalidDeviceId => f.write_str("missing or invalid 32-byte device ID"),
            Self::InvalidUrl(u) => write!(f, "invalid discovery URL: {u}"),
            Self::InvalidJson(msg) => write!(f, "invalid discovery JSON: {msg}"),
            Self::Proto(err) => write!(f, "discovery protobuf error: {err}"),
            Self::Io(err) => write!(f, "discovery I/O error: {err}"),
        }
    }
}

impl std::error::Error for DiscoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Proto(err) => Some(err),
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<ProtoError> for DiscoveryError {
    fn from(err: ProtoError) -> Self {
        Self::Proto(err)
    }
}

impl From<io::Error> for DiscoveryError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
