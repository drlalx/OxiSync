//! X.509 certificate handling, 56-character Syncthing device IDs, and QR encoding.

#![forbid(unsafe_code)]

mod device_id;
mod pem;
mod qr;

use std::fmt;

pub use device_id::DeviceId;
pub use pem::{MAX_PEM_BYTES, extract_first_pem_block};
pub use qr::QrMatrix;

/// Errors returned by Device ID parsing, PEM extraction, and QR generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    /// Input contained a character outside the Base32 alphabet.
    InvalidCharacter(char),
    /// Cleaned Device ID length was neither 52 nor 56 characters.
    InvalidLength(usize),
    /// A Luhn-mod-32 check digit failed validation.
    InvalidCheckDigit {
        /// 1-based group index (`1..=4`).
        group: usize,
        /// Expected check character.
        expected: char,
        /// Supplied check character.
        actual: char,
    },
    /// Unused trailing padding bits in the 52-character Base32 payload were non-zero.
    NonZeroPaddingBits,
    /// PEM input exceeded [`MAX_PEM_BYTES`].
    PemTooLarge {
        /// Supplied byte length.
        len: usize,
        /// Configured limit.
        max: usize,
    },
    /// Requested PEM block label was not found or missing its END marker.
    PemBlockNotFound(String),
    /// Base64 payload inside a PEM block was malformed.
    InvalidBase64,
    /// QR code encoding failed.
    QrEncoding,
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCharacter(ch) => write!(f, "invalid character in device ID: {ch:?}"),
            Self::InvalidLength(len) => {
                write!(f, "invalid device ID length {len} (expected 52 or 56)")
            }
            Self::InvalidCheckDigit {
                group,
                expected,
                actual,
            } => write!(
                f,
                "invalid check digit in group {group}: expected '{expected}', got '{actual}'"
            ),
            Self::NonZeroPaddingBits => f.write_str("non-zero trailing padding bits in device ID"),
            Self::PemTooLarge { len, max } => {
                write!(f, "PEM input too large: {len} bytes (max {max})")
            }
            Self::PemBlockNotFound(label) => {
                write!(f, "PEM block '{label}' not found or unterminated")
            }
            Self::InvalidBase64 => f.write_str("invalid Base64 payload in PEM block"),
            Self::QrEncoding => f.write_str("failed to encode QR code"),
        }
    }
}

impl std::error::Error for IdentityError {}
