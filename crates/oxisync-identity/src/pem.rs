//! Safe, dependency-free RFC 7468 PEM block extraction and Base64 decoding.

use crate::IdentityError;

/// Maximum permitted PEM input size (256 KiB) to guard against oversized inputs.
pub const MAX_PEM_BYTES: usize = 256 * 1024;

/// Extracts and Base64-decodes the first PEM block matching `label`
/// (e.g. `"CERTIFICATE"` or `"PRIVATE KEY"`).
///
/// # Errors
/// Returns [`IdentityError`] if the input exceeds [`MAX_PEM_BYTES`], no block
/// with the requested label is found, or its Base64 payload is malformed.
pub fn extract_first_pem_block(pem_text: &str, label: &str) -> Result<Vec<u8>, IdentityError> {
    if pem_text.len() > MAX_PEM_BYTES {
        return Err(IdentityError::PemTooLarge {
            len: pem_text.len(),
            max: MAX_PEM_BYTES,
        });
    }

    let begin_marker = format!("-----BEGIN {label}-----");
    let end_marker = format!("-----END {label}-----");

    let mut in_block = false;
    let mut b64 = String::new();
    let mut found_end = false;

    for raw_line in pem_text.lines() {
        let line = raw_line.trim();
        if !in_block {
            if line == begin_marker {
                in_block = true;
            }
            continue;
        }
        if line == end_marker {
            found_end = true;
            break;
        }
        if line.is_empty() {
            continue;
        }
        b64.push_str(line);
    }

    if !in_block || !found_end {
        return Err(IdentityError::PemBlockNotFound(label.to_owned()));
    }

    decode_base64(&b64)
}

fn base64_value(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(26 + (b - b'a')),
        b'0'..=b'9' => Some(52 + (b - b'0')),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, IdentityError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(IdentityError::InvalidBase64);
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let total_chunks = bytes.len() / 4;

    let (chunks, remainder) = bytes.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(IdentityError::InvalidBase64);
    }

    for (chunk_idx, &[c0, c1, c2, c3]) in chunks.iter().enumerate() {
        let is_last = chunk_idx + 1 == total_chunks;
        let v0 = base64_value(c0).ok_or(IdentityError::InvalidBase64)?;
        let v1 = base64_value(c1).ok_or(IdentityError::InvalidBase64)?;

        out.push((v0 << 2) | (v1 >> 4));

        match (c2, c3) {
            (b'=', b'=') if is_last => {
                if (v1 & 0x0F) != 0 {
                    return Err(IdentityError::InvalidBase64);
                }
            }
            (b'=', _) => return Err(IdentityError::InvalidBase64),
            (_, b'=') if is_last => {
                let v2 = base64_value(c2).ok_or(IdentityError::InvalidBase64)?;
                if (v2 & 0x03) != 0 {
                    return Err(IdentityError::InvalidBase64);
                }
                out.push(((v1 & 0x0F) << 4) | (v2 >> 2));
            }
            (_, b'=') => return Err(IdentityError::InvalidBase64),
            _ => {
                let v2 = base64_value(c2).ok_or(IdentityError::InvalidBase64)?;
                let v3 = base64_value(c3).ok_or(IdentityError::InvalidBase64)?;
                out.push(((v1 & 0x0F) << 4) | (v2 >> 2));
                out.push(((v2 & 0x03) << 6) | v3);
            }
        }
    }

    Ok(out)
}
