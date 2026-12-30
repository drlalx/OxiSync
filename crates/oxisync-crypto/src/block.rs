//! XChaCha20-Poly1305 encrypted file block sealing and opening.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use crate::CryptoError;
use crate::kdf::FileKey;

/// Length of an XChaCha20-Poly1305 nonce in bytes.
pub const NONCE_SIZE: usize = 24;
/// Length of a Poly1305 authentication tag in bytes.
pub const TAG_SIZE: usize = 16;

/// Encrypts a single file block with a fresh OS random 24-byte nonce.
/// Output format: `nonce (24 B) || ciphertext || tag (16 B)`.
///
/// # Errors
/// Returns [`CryptoError::EncryptionFailed`] on CSPRNG or AEAD failure.
pub fn encrypt_block(file_key: &FileKey, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut nonce = [0u8; NONCE_SIZE];
    getrandom::fill(&mut nonce).map_err(|_| CryptoError::EncryptionFailed)?;
    encrypt_block_with_nonce(file_key, &nonce, plaintext)
}

/// Encrypts a single file block with an explicit nonce (for deterministic tests).
///
/// # Errors
/// Returns [`CryptoError::EncryptionFailed`] on AEAD failure.
pub fn encrypt_block_with_nonce(
    file_key: &FileKey,
    nonce: &[u8; NONCE_SIZE],
    plaintext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let cipher = XChaCha20Poly1305::new(file_key.as_bytes().into());
    let ct = cipher
        .encrypt(&XNonce::from(*nonce), plaintext)
        .map_err(|_| CryptoError::EncryptionFailed)?;
    let mut out = Vec::with_capacity(NONCE_SIZE + ct.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts and authenticates an encrypted file block produced by [`encrypt_block`].
///
/// # Errors
/// Returns [`CryptoError::AuthFailed`] if truncated or tampered.
pub fn decrypt_block(file_key: &FileKey, sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let Some((nonce_slice, ct)) = sealed.split_at_checked(NONCE_SIZE) else {
        return Err(CryptoError::AuthFailed);
    };
    if ct.len() < TAG_SIZE {
        return Err(CryptoError::AuthFailed);
    }
    let mut nonce = [0u8; NONCE_SIZE];
    nonce.copy_from_slice(nonce_slice);
    let cipher = XChaCha20Poly1305::new(file_key.as_bytes().into());
    cipher
        .decrypt(&XNonce::from(nonce), ct)
        .map_err(|_| CryptoError::AuthFailed)
}
