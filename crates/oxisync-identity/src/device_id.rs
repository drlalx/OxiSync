//! Syncthing-compatible Device ID computation, parsing, Luhn-mod-32 validation,
//! and canonical formatting.

use std::fmt;
use std::str::FromStr;

use sha2::{Digest, Sha256};

use crate::{IdentityError, pem};

/// Standard RFC 4648 Base32 alphabet used by Syncthing Device IDs.
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Cryptographic 256-bit Syncthing Device ID derived from the SHA-256 hash of
/// a peer's DER-encoded X.509 certificate.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId([u8; 32]);

impl DeviceId {
    /// Creates a [`DeviceId`] directly from its 32-byte SHA-256 digest.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Computes a [`DeviceId`] as the SHA-256 digest of a DER-encoded X.509 certificate.
    #[must_use]
    pub fn from_cert_der(der: &[u8]) -> Self {
        let digest = Sha256::digest(der);
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        Self(out)
    }

    /// Extracts the first `CERTIFICATE` PEM block from `pem_text` and computes
    /// its [`DeviceId`].
    ///
    /// # Errors
    /// Returns [`IdentityError`] if the PEM block is missing, oversized, or invalid Base64.
    pub fn from_cert_pem(pem_text: &str) -> Result<Self, IdentityError> {
        let der = pem::extract_first_pem_block(pem_text, "CERTIFICATE")?;
        Ok(Self::from_cert_der(&der))
    }

    /// Returns the raw 32-byte SHA-256 digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Returns the canonical 56-character Syncthing representation grouped as
    /// eight 7-character blocks separated by hyphens (`-`).
    #[must_use]
    pub fn to_canonical_string(&self) -> String {
        let b32 = base32_encode_no_pad(&self.0);
        let mut with_checks = String::with_capacity(56);
        for chunk in b32.as_bytes().chunks(13) {
            for &b in chunk {
                with_checks.push(b as char);
            }
            if let Some(check) = luhn_check_char(chunk) {
                with_checks.push(check as char);
            }
        }
        format_groups(&with_checks)
    }

    /// Returns the short 7-character ID prefix (first block of the canonical string).
    #[must_use]
    pub fn short_id(&self) -> String {
        self.to_canonical_string().chars().take(7).collect()
    }

    /// Parses a Syncthing Device ID in either:
    /// - canonical 56-character form (with 4 Luhn-mod-32 check characters), or
    /// - legacy/API 52-character Base32 form (without check characters).
    ///
    /// Hyphens and ASCII whitespace are ignored; input is matched case-insensitively.
    ///
    /// # Errors
    /// Returns [`IdentityError`] if the length, alphabet, trailing padding bits,
    /// or any Luhn-mod-32 check character is invalid.
    pub fn parse(input: &str) -> Result<Self, IdentityError> {
        let mut cleaned = Vec::with_capacity(56);
        for b in input.bytes() {
            if b == b'-' || b.is_ascii_whitespace() {
                continue;
            }
            let upper = b.to_ascii_uppercase();
            if base32_value(upper).is_none() {
                return Err(IdentityError::InvalidCharacter(b as char));
            }
            cleaned.push(upper);
        }

        let b32_52: Vec<u8> = match cleaned.len() {
            56 => {
                let mut payload = Vec::with_capacity(52);
                for (group_idx, group) in cleaned.chunks(14).enumerate() {
                    let Some((&given_check, data)) = group.split_last() else {
                        return Err(IdentityError::InvalidLength(cleaned.len()));
                    };
                    let expected =
                        luhn_check_char(data).ok_or(IdentityError::InvalidLength(cleaned.len()))?;
                    if given_check != expected {
                        return Err(IdentityError::InvalidCheckDigit {
                            group: group_idx + 1,
                            expected: expected as char,
                            actual: given_check as char,
                        });
                    }
                    payload.extend_from_slice(data);
                }
                payload
            }
            52 => cleaned,
            other => return Err(IdentityError::InvalidLength(other)),
        };

        let bytes = base32_decode_52(&b32_52)?;
        Ok(Self(bytes))
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_string())
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.to_canonical_string())
    }
}

impl FromStr for DeviceId {
    type Err = IdentityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

fn base32_value(ch: u8) -> Option<u8> {
    match ch {
        b'A'..=b'Z' => Some(ch - b'A'),
        b'2'..=b'7' => Some(26 + (ch - b'2')),
        _ => None,
    }
}

fn luhn_check_char(chunk: &[u8]) -> Option<u8> {
    let mut factor: u32 = 1;
    let mut sum: u32 = 0;
    for &ch in chunk {
        let cp = u32::from(base32_value(ch)?);
        let mut addend = factor * cp;
        factor = if factor == 2 { 1 } else { 2 };
        addend = (addend / 32) + (addend % 32);
        sum += addend;
    }
    let rem = sum % 32;
    let check_code = ((32 - rem) % 32) as usize;
    BASE32_ALPHABET.get(check_code).copied()
}

fn base32_encode_no_pad(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(52);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1F) as usize;
            if let Some(&ch) = BASE32_ALPHABET.get(idx) {
                out.push(ch as char);
            }
        }
    }
    if bits > 0 {
        let idx = ((buffer << (5 - bits)) & 0x1F) as usize;
        if let Some(&ch) = BASE32_ALPHABET.get(idx) {
            out.push(ch as char);
        }
    }
    out
}

fn base32_decode_52(chars: &[u8]) -> Result<[u8; 32], IdentityError> {
    if chars.len() != 52 {
        return Err(IdentityError::InvalidLength(chars.len()));
    }
    let mut out = [0u8; 32];
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    let mut out_iter = out.iter_mut();
    for &ch in chars {
        let val = base32_value(ch).ok_or(IdentityError::InvalidCharacter(ch as char))?;
        buffer = (buffer << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            let byte = ((buffer >> bits) & 0xFF) as u8;
            if let Some(slot) = out_iter.next() {
                *slot = byte;
            }
            buffer &= (1u32 << bits).saturating_sub(1);
        }
    }
    // 52 * 5 = 260 bits = 32 * 8 + 4 trailing bits; they must be zero in canonical Base32.
    if bits != 4 || buffer != 0 {
        return Err(IdentityError::NonZeroPaddingBits);
    }
    Ok(out)
}

fn format_groups(s: &str) -> String {
    let mut out = String::with_capacity(63);
    for (idx, chunk) in s.as_bytes().chunks(7).enumerate() {
        if idx > 0 {
            out.push('-');
        }
        for &b in chunk {
            out.push(b as char);
        }
    }
    out
}
