//! QR code matrix generation for Syncthing Device IDs using `qrcodegen`.

use qrcodegen::{QrCode, QrCodeEcc};

use crate::{DeviceId, IdentityError};

/// Square boolean QR code matrix (`true` = dark module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    /// Encodes arbitrary UTF-8 text into a QR matrix at medium error correction.
    ///
    /// # Errors
    /// Returns [`IdentityError::QrEncoding`] if `text` exceeds QR capacity.
    pub fn encode_text(text: &str) -> Result<Self, IdentityError> {
        let qr =
            QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|_| IdentityError::QrEncoding)?;
        let size_i32 = qr.size();
        let size = usize::try_from(size_i32).map_err(|_| IdentityError::QrEncoding)?;
        let mut modules = Vec::with_capacity(size.saturating_mul(size));
        for y in 0..size_i32 {
            for x in 0..size_i32 {
                modules.push(qr.get_module(x, y));
            }
        }
        Ok(Self { size, modules })
    }

    /// Width and height of the QR matrix in modules.
    #[must_use]
    pub const fn size(&self) -> usize {
        self.size
    }

    /// Returns `true` if the module at `(x, y)` is dark, or `false` if light or out of bounds.
    #[must_use]
    pub fn get(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        let idx = y.saturating_mul(self.size).saturating_add(x);
        self.modules.get(idx).copied().unwrap_or(false)
    }

    /// Renders the QR matrix as compact ASCII art using `##` for dark modules.
    #[must_use]
    pub fn to_ascii(&self) -> String {
        let mut out = String::new();
        for y in 0..self.size {
            for x in 0..self.size {
                out.push_str(if self.get(x, y) { "##" } else { "  " });
            }
            out.push('\n');
        }
        out
    }
}

impl DeviceId {
    /// Generates a QR code matrix encoding this Device ID's canonical string.
    ///
    /// # Errors
    /// Returns [`IdentityError::QrEncoding`] on unexpected encoding failure.
    pub fn to_qr_matrix(&self) -> Result<QrMatrix, IdentityError> {
        QrMatrix::encode_text(&self.to_canonical_string())
    }
}
