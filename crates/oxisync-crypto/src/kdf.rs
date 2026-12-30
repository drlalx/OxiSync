//! Syncthing `ReceiveEncrypted` key derivation (scrypt + HKDF-SHA256).

use hkdf::Hkdf;
use scrypt::{Params, scrypt};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::CryptoError;

/// Canonical Syncthing scrypt parameters (`log_n = 15` → `N = 32768`, `r = 8`, `p = 1`).
pub const SYNCTHING_SCRYPT_LOG_N: u8 = 15;
/// Canonical Syncthing scrypt block size parameter.
pub const SYNCTHING_SCRYPT_R: u32 = 8;
/// Canonical Syncthing scrypt parallelism parameter.
pub const SYNCTHING_SCRYPT_P: u32 = 1;

const FOLDER_KEY_PREFIX: &[u8] = b"syncthing";
const TOKEN_LABEL: &[u8] = b"token";
const FILE_KEY_PREFIX: &[u8] = b"file";

/// 32-byte derived folder encryption key, automatically zeroized on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct FolderKey([u8; 32]);

impl std::fmt::Debug for FolderKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FolderKey([REDACTED])")
    }
}

impl FolderKey {
    /// Wraps raw 32-byte key material.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Exposes raw 32-byte key material for cryptographic primitives.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// 32-byte per-file key derived from a [`FolderKey`] and relative path.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct FileKey([u8; 32]);

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey([REDACTED])")
    }
}

impl FileKey {
    /// Exposes raw 32-byte per-file key material.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Derives a Syncthing [`FolderKey`] using the canonical scrypt cost parameters.
///
/// # Errors
/// Returns [`CryptoError::KeyDerivation`] if scrypt fails.
pub fn derive_folder_key(password: &str, folder_id: &str) -> Result<FolderKey, CryptoError> {
    derive_folder_key_with_params(
        password,
        folder_id,
        SYNCTHING_SCRYPT_LOG_N,
        SYNCTHING_SCRYPT_R,
        SYNCTHING_SCRYPT_P,
    )
}

/// Derives a [`FolderKey`] using caller-specified scrypt parameters (useful for fast unit tests).
///
/// # Errors
/// Returns [`CryptoError::KeyDerivation`] if parameters are invalid.
pub fn derive_folder_key_with_params(
    password: &str,
    folder_id: &str,
    log_n: u8,
    r: u32,
    p: u32,
) -> Result<FolderKey, CryptoError> {
    let params = Params::new(log_n, r, p).map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
    let mut salt = Vec::with_capacity(FOLDER_KEY_PREFIX.len() + folder_id.len());
    salt.extend_from_slice(FOLDER_KEY_PREFIX);
    salt.extend_from_slice(folder_id.as_bytes());

    let mut out = [0u8; 32];
    scrypt(password.as_bytes(), &salt, &params, &mut out)
        .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
    Ok(FolderKey(out))
}

/// Derives the 32-byte password verification token sent in BEP `ClusterConfig`.
///
/// # Errors
/// Returns [`CryptoError::KeyDerivation`] on HKDF expansion failure.
pub fn derive_password_token(
    folder_key: &FolderKey,
    folder_id: &str,
) -> Result<[u8; 32], CryptoError> {
    let hk = Hkdf::<Sha256>::new(Some(folder_key.as_bytes()), TOKEN_LABEL);
    let mut out = [0u8; 32];
    hk.expand(folder_id.as_bytes(), &mut out)
        .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
    Ok(out)
}

/// Derives a deterministic 32-byte per-file encryption key via HKDF-SHA256.
///
/// # Errors
/// Returns [`CryptoError::KeyDerivation`] on HKDF expansion failure.
pub fn derive_file_key(folder_key: &FolderKey, rel_path: &str) -> Result<FileKey, CryptoError> {
    let mut info = Vec::with_capacity(FILE_KEY_PREFIX.len() + rel_path.len());
    info.extend_from_slice(FILE_KEY_PREFIX);
    info.extend_from_slice(rel_path.as_bytes());

    let hk = Hkdf::<Sha256>::new(Some(folder_key.as_bytes()), &[]);
    let mut out = [0u8; 32];
    hk.expand(&info, &mut out)
        .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
    Ok(FileKey(out))
}
