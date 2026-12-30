//! Sans-I/O Syncthing Relay Protocol v1 framing codec (`bep-relay`).
//!
//! Frame layout: `4-byte BE magic (0x9E79BC40) | 4-byte BE type | 4-byte BE len | XDR payload`.

use crate::NetError;

/// Magic number prefixing every Syncthing Relay v1 frame.
pub const RELAY_MAGIC: u32 = 0x9E79_BC40;

/// Maximum permitted relay control frame payload (64 KiB).
pub const MAX_RELAY_PAYLOAD: usize = 64 * 1024;

/// Relay Protocol v1 control messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayMessage {
    /// Keep-alive ping (`type 0`).
    Ping,
    /// Keep-alive pong (`type 1`).
    Pong,
    /// Permanent listener registration (`type 2`).
    JoinRelayRequest,
    /// Temporary session join carrying the session key (`type 3`).
    JoinSessionRequest {
        /// Opaque session key from `SessionInvitation`.
        key: Vec<u8>,
    },
    /// Status response (`type 4`).
    Response {
        /// Numeric status (`0` = success).
        code: i32,
        /// Human-readable message.
        message: String,
    },
    /// Peer-initiated relay dial request (`type 5`).
    ConnectRequest {
        /// Target 32-byte Device ID.
        id: Vec<u8>,
    },
    /// Relay invitation sent to a listening peer (`type 6`).
    SessionInvitation {
        /// Initiating peer's 32-byte Device ID.
        from: Vec<u8>,
        /// Random session key for `JoinSessionRequest`.
        key: Vec<u8>,
        /// Optional relay session address bytes (empty = same address).
        address: Vec<u8>,
        /// Session port (big-endian u16 stored in XDR u32).
        port: u16,
        /// True if client should act as TLS server.
        server_socket: bool,
    },
}

fn push_xdr_bytes(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    let pad = (4 - (data.len() % 4)) % 4;
    out.resize(out.len() + pad, 0);
}

fn read_xdr_bytes<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8], NetError> {
    let Some((len_b, after_len)) = rest.split_at_checked(4) else {
        return Err(NetError::InvalidRelayFrame("truncated XDR length"));
    };
    let len = u32::from_be_bytes([
        len_b.first().copied().unwrap_or(0),
        len_b.get(1).copied().unwrap_or(0),
        len_b.get(2).copied().unwrap_or(0),
        len_b.get(3).copied().unwrap_or(0),
    ]) as usize;
    let pad = (4 - (len % 4)) % 4;
    let total = len
        .checked_add(pad)
        .ok_or(NetError::InvalidRelayFrame("XDR length overflow"))?;
    let Some((padded, tail)) = after_len.split_at_checked(total) else {
        return Err(NetError::InvalidRelayFrame("truncated XDR bytes"));
    };
    *rest = tail;
    padded
        .get(..len)
        .ok_or(NetError::InvalidRelayFrame("invalid XDR slice"))
}

fn read_u32(rest: &mut &[u8]) -> Result<u32, NetError> {
    let Some((b, tail)) = rest.split_at_checked(4) else {
        return Err(NetError::InvalidRelayFrame("truncated u32"));
    };
    *rest = tail;
    Ok(u32::from_be_bytes([
        b.first().copied().unwrap_or(0),
        b.get(1).copied().unwrap_or(0),
        b.get(2).copied().unwrap_or(0),
        b.get(3).copied().unwrap_or(0),
    ]))
}

/// Encodes a [`RelayMessage`] into its binary Relay v1 wire frame.
#[must_use]
pub fn encode_relay_message(msg: &RelayMessage) -> Vec<u8> {
    let mut payload = Vec::new();
    let msg_type: u32 = match msg {
        RelayMessage::Ping => 0,
        RelayMessage::Pong => 1,
        RelayMessage::JoinRelayRequest => 2,
        RelayMessage::JoinSessionRequest { key } => {
            push_xdr_bytes(&mut payload, key);
            3
        }
        RelayMessage::Response { code, message } => {
            payload.extend_from_slice(&code.to_be_bytes());
            push_xdr_bytes(&mut payload, message.as_bytes());
            4
        }
        RelayMessage::ConnectRequest { id } => {
            push_xdr_bytes(&mut payload, id);
            5
        }
        RelayMessage::SessionInvitation {
            from,
            key,
            address,
            port,
            server_socket,
        } => {
            push_xdr_bytes(&mut payload, from);
            push_xdr_bytes(&mut payload, key);
            push_xdr_bytes(&mut payload, address);
            payload.extend_from_slice(&u32::from(*port).to_be_bytes());
            payload.extend_from_slice(&u32::from(*server_socket).to_be_bytes());
            6
        }
    };

    let mut out = Vec::with_capacity(12 + payload.len());
    out.extend_from_slice(&RELAY_MAGIC.to_be_bytes());
    out.extend_from_slice(&msg_type.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Decodes one Relay v1 frame from `buf`, returning `Ok(None)` when incomplete.
///
/// # Errors
/// Returns [`NetError::InvalidRelayFrame`] on bad magic, oversized payload,
/// unknown type, or truncated XDR fields.
pub fn decode_relay_message(buf: &[u8]) -> Result<Option<(RelayMessage, usize)>, NetError> {
    if buf.len() < 12 {
        return Ok(None);
    }
    let mut hdr = buf;
    let magic = read_u32(&mut hdr)?;
    if magic != RELAY_MAGIC {
        return Err(NetError::InvalidRelayFrame("invalid relay magic"));
    }
    let msg_type = read_u32(&mut hdr)?;
    let len = read_u32(&mut hdr)? as usize;
    if len > MAX_RELAY_PAYLOAD {
        return Err(NetError::InvalidRelayFrame("relay payload exceeds limit"));
    }
    let Some((mut payload, _)) = hdr.split_at_checked(len) else {
        return Ok(None);
    };

    let msg = match msg_type {
        0 => RelayMessage::Ping,
        1 => RelayMessage::Pong,
        2 => RelayMessage::JoinRelayRequest,
        3 => RelayMessage::JoinSessionRequest {
            key: read_xdr_bytes(&mut payload)?.to_vec(),
        },
        4 => {
            let code = read_u32(&mut payload)? as i32;
            let raw = read_xdr_bytes(&mut payload)?;
            let message = std::str::from_utf8(raw)
                .map_err(|_| NetError::InvalidRelayFrame("invalid UTF-8 in response"))?
                .to_owned();
            RelayMessage::Response { code, message }
        }
        5 => RelayMessage::ConnectRequest {
            id: read_xdr_bytes(&mut payload)?.to_vec(),
        },
        6 => {
            let from = read_xdr_bytes(&mut payload)?.to_vec();
            let key = read_xdr_bytes(&mut payload)?.to_vec();
            let address = read_xdr_bytes(&mut payload)?.to_vec();
            let port_u32 = read_u32(&mut payload)?;
            let port = u16::try_from(port_u32)
                .map_err(|_| NetError::InvalidRelayFrame("invitation port overflow"))?;
            let server_socket = read_u32(&mut payload)? != 0;
            RelayMessage::SessionInvitation {
                from,
                key,
                address,
                port,
                server_socket,
            }
        }
        _ => return Err(NetError::InvalidRelayFrame("unknown relay message type")),
    };

    Ok(Some((msg, 12 + len)))
}
