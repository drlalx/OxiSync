//! BEP v1.0/v2.0 wire framing for `Hello` and post-authentication messages
//! (including raw LZ4 block compression with strict size limits).

use crate::{BepMessage, Header, Hello, MessageCompression, ProtoError};

/// Magic 32-bit big-endian prefix for Syncthing BEP pre-auth `Hello` frames.
pub const HELLO_MAGIC: u32 = 0x2EA7_D90B;

/// Hard upper bound on any encoded or decompressed BEP message payload (64 MiB).
pub const MAX_MESSAGE_SIZE: usize = 64 * 1024 * 1024;

/// Hard upper bound on a BEP frame header (1 KiB).
pub const MAX_HEADER_SIZE: usize = 1024;

/// Encodes a pre-auth `Hello` frame (`4-byte BE magic + 2-byte BE len + protobuf`).
///
/// # Errors
/// Returns [`ProtoError::MessageTooLarge`] if the encoded `Hello` exceeds `u16::MAX`.
pub fn encode_hello(hello: &Hello) -> Result<Vec<u8>, ProtoError> {
    let payload = hello.encode();
    let len = u16::try_from(payload.len()).map_err(|_| ProtoError::MessageTooLarge {
        len: payload.len(),
        max: usize::from(u16::MAX),
    })?;
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(&HELLO_MAGIC.to_be_bytes());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes a pre-auth `Hello` frame from `buf`.
///
/// Returns `Ok(None)` when `buf` does not yet hold the complete frame.
///
/// # Errors
/// Returns [`ProtoError`] on bad magic or malformed protobuf.
pub fn decode_hello(buf: &[u8]) -> Result<Option<(Hello, usize)>, ProtoError> {
    if buf.len() < 6 {
        return Ok(None);
    }
    let Some((magic_slice, rest)) = buf.split_at_checked(4) else {
        return Ok(None);
    };
    let magic = u32::from_be_bytes([
        magic_slice.first().copied().unwrap_or(0),
        magic_slice.get(1).copied().unwrap_or(0),
        magic_slice.get(2).copied().unwrap_or(0),
        magic_slice.get(3).copied().unwrap_or(0),
    ]);
    if magic != HELLO_MAGIC {
        return Err(ProtoError::InvalidHelloMagic(magic));
    }
    let Some((len_slice, after_len)) = rest.split_at_checked(2) else {
        return Ok(None);
    };
    let len = usize::from(u16::from_be_bytes([
        len_slice.first().copied().unwrap_or(0),
        len_slice.get(1).copied().unwrap_or(0),
    ]));
    let Some((payload, _)) = after_len.split_at_checked(len) else {
        return Ok(None);
    };
    let hello = Hello::decode(payload)?;
    Ok(Some((hello, 6 + len)))
}

/// Encodes a post-authentication BEP message frame:
/// `2-byte BE header_len + header + 4-byte BE msg_len + payload`.
///
/// When `compression` is [`MessageCompression::Lz4`], the payload is
/// `4-byte BE uncompressed_len + raw LZ4 block`.
///
/// # Errors
/// Returns [`ProtoError::MessageTooLarge`] if header or payload exceeds limits.
pub fn encode_message(
    msg: &BepMessage,
    compression: MessageCompression,
) -> Result<Vec<u8>, ProtoError> {
    let raw_payload = msg.encode_payload();
    if raw_payload.len() > MAX_MESSAGE_SIZE {
        return Err(ProtoError::MessageTooLarge {
            len: raw_payload.len(),
            max: MAX_MESSAGE_SIZE,
        });
    }

    let body: Vec<u8> = match compression {
        MessageCompression::None => raw_payload,
        MessageCompression::Lz4 => {
            let uncompressed_len =
                u32::try_from(raw_payload.len()).map_err(|_| ProtoError::MessageTooLarge {
                    len: raw_payload.len(),
                    max: MAX_MESSAGE_SIZE,
                })?;
            let compressed = lz4_flex::block::compress(&raw_payload);
            let mut buf = Vec::with_capacity(4 + compressed.len());
            buf.extend_from_slice(&uncompressed_len.to_be_bytes());
            buf.extend_from_slice(&compressed);
            buf
        }
    };

    let header = Header {
        msg_type: msg.message_type(),
        compression,
    }
    .encode();
    let header_len = u16::try_from(header.len()).map_err(|_| ProtoError::MessageTooLarge {
        len: header.len(),
        max: MAX_HEADER_SIZE,
    })?;
    let body_len = u32::try_from(body.len()).map_err(|_| ProtoError::MessageTooLarge {
        len: body.len(),
        max: MAX_MESSAGE_SIZE,
    })?;

    let mut out = Vec::with_capacity(2 + header.len() + 4 + body.len());
    out.extend_from_slice(&header_len.to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&body_len.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Decodes a single post-authentication BEP message frame from `buf`.
///
/// Returns `Ok(None)` when `buf` does not yet contain the complete frame.
///
/// # Errors
/// Returns [`ProtoError`] if the frame exceeds size limits, fails LZ4
/// decompression, or contains invalid protobuf data.
pub fn decode_message(buf: &[u8]) -> Result<Option<(BepMessage, usize)>, ProtoError> {
    let Some((hdr_len_bytes, after_hdr_len)) = buf.split_at_checked(2) else {
        return Ok(None);
    };
    let hdr_len = usize::from(u16::from_be_bytes([
        hdr_len_bytes.first().copied().unwrap_or(0),
        hdr_len_bytes.get(1).copied().unwrap_or(0),
    ]));
    if hdr_len > MAX_HEADER_SIZE {
        return Err(ProtoError::MessageTooLarge {
            len: hdr_len,
            max: MAX_HEADER_SIZE,
        });
    }

    let Some((hdr_bytes, after_hdr)) = after_hdr_len.split_at_checked(hdr_len) else {
        return Ok(None);
    };
    let Some((msg_len_bytes, after_msg_len)) = after_hdr.split_at_checked(4) else {
        return Ok(None);
    };
    let msg_len = u32::from_be_bytes([
        msg_len_bytes.first().copied().unwrap_or(0),
        msg_len_bytes.get(1).copied().unwrap_or(0),
        msg_len_bytes.get(2).copied().unwrap_or(0),
        msg_len_bytes.get(3).copied().unwrap_or(0),
    ]) as usize;
    if msg_len > MAX_MESSAGE_SIZE {
        return Err(ProtoError::MessageTooLarge {
            len: msg_len,
            max: MAX_MESSAGE_SIZE,
        });
    }

    let Some((body, _)) = after_msg_len.split_at_checked(msg_len) else {
        return Ok(None);
    };
    let total_consumed = 2 + hdr_len + 4 + msg_len;
    let header = Header::decode(hdr_bytes)?;

    let msg = match header.compression {
        MessageCompression::None => BepMessage::decode_payload(header.msg_type, body)?,
        MessageCompression::Lz4 => {
            let Some((ulen_bytes, compressed)) = body.split_at_checked(4) else {
                return Err(ProtoError::DecompressionFailed(
                    "LZ4 frame missing 4-byte uncompressed length".to_owned(),
                ));
            };
            let expected_len = u32::from_be_bytes([
                ulen_bytes.first().copied().unwrap_or(0),
                ulen_bytes.get(1).copied().unwrap_or(0),
                ulen_bytes.get(2).copied().unwrap_or(0),
                ulen_bytes.get(3).copied().unwrap_or(0),
            ]) as usize;
            if expected_len > MAX_MESSAGE_SIZE {
                return Err(ProtoError::MessageTooLarge {
                    len: expected_len,
                    max: MAX_MESSAGE_SIZE,
                });
            }
            let decompressed = lz4_flex::block::decompress(compressed, expected_len)
                .map_err(|e| ProtoError::DecompressionFailed(e.to_string()))?;
            if decompressed.len() != expected_len {
                return Err(ProtoError::DecompressionFailed(format!(
                    "expected {expected_len} bytes, got {}",
                    decompressed.len()
                )));
            }
            BepMessage::decode_payload(header.msg_type, &decompressed)?
        }
    };

    Ok(Some((msg, total_consumed)))
}
