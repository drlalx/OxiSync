//! TLS 1.3/1.2 peer-pinned BEP transport over TCP and Relay Protocol v1 wire codec.

#![forbid(unsafe_code)]

mod bep_stream;
mod certgen;
pub mod nat;
mod relay;
mod tls;

use std::fmt;
use std::io;

use oxisync_identity::IdentityError;
use oxisync_proto::ProtoError;

pub use bep_stream::{BepConnection, BepTcpListener, connect_tcp};
pub use nat::{
    ConnectionRole, STUN_MAGIC_COOKIE, decode_natpmp_external_ip_response,
    decode_stun_xor_mapped_ipv4, encode_natpmp_external_ip_request, encode_natpmp_map_request,
    encode_pcp_map_request, encode_stun_binding_request,
};
pub use relay::{
    MAX_RELAY_PAYLOAD, RELAY_MAGIC, RelayMessage, decode_relay_message, encode_relay_message,
};
pub use tls::{BEP_ALPN, TlsIdentity, build_client_config, build_server_config};

/// Errors produced by mTLS handshakes, BEP streams, or relay framing.
#[derive(Debug)]
pub enum NetError {
    /// Underlying socket/stream I/O error.
    Io(io::Error),
    /// Peer closed the stream mid-frame.
    UnexpectedEof,
    /// TLS configuration or handshake error.
    Tls(String),
    /// Negotiated ALPN did not match `bep/1.0`.
    AlpnMismatch,
    /// Remote peer presented no TLS certificate.
    MissingPeerCert,
    /// Invalid certificate or private key PEM.
    Identity(IdentityError),
    /// Unsupported or missing private key block.
    InvalidKey(&'static str),
    /// BEP framing, protobuf, compression, or session error.
    Proto(ProtoError),
    /// Malformed Relay v1 control frame.
    InvalidRelayFrame(&'static str),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "network I/O error: {err}"),
            Self::UnexpectedEof => f.write_str("unexpected end of BEP stream"),
            Self::Tls(msg) => write!(f, "TLS error: {msg}"),
            Self::AlpnMismatch => f.write_str("ALPN protocol mismatch (expected bep/1.0)"),
            Self::MissingPeerCert => f.write_str("remote peer presented no TLS certificate"),
            Self::Identity(err) => write!(f, "identity error: {err}"),
            Self::InvalidKey(msg) => write!(f, "invalid private key: {msg}"),
            Self::Proto(err) => write!(f, "BEP protocol error: {err}"),
            Self::InvalidRelayFrame(msg) => write!(f, "invalid relay frame: {msg}"),
        }
    }
}

impl std::error::Error for NetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Identity(err) => Some(err),
            Self::Proto(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for NetError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<IdentityError> for NetError {
    fn from(err: IdentityError) -> Self {
        Self::Identity(err)
    }
}

impl From<ProtoError> for NetError {
    fn from(err: ProtoError) -> Self {
        Self::Proto(err)
    }
}
