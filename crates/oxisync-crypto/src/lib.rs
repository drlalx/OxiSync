//! Syncthing `ReceiveEncrypted` cryptography: scrypt + HKDF key derivation,
//! RFC 5297 AES-256-SIV path encryption, and XChaCha20-Poly1305 block AEAD.

#![forbid(unsafe_code)]

mod block;
mod kdf;
mod siv;

use std::fmt;

pub use block::{NONCE_SIZE, TAG_SIZE, decrypt_block, encrypt_block, encrypt_block_with_nonce};
pub use kdf::{
    FileKey, FolderKey, SYNCTHING_SCRYPT_LOG_N, SYNCTHING_SCRYPT_P, SYNCTHING_SCRYPT_R,
    derive_file_key, derive_folder_key, derive_folder_key_with_params, derive_password_token,
};
pub use siv::{
    ENCRYPTED_DIR_PREFIX, aes256_siv_decrypt, aes256_siv_encrypt, decrypt_path, encrypt_path,
};

/// Errors produced by key derivation, AES-SIV path encryption, or AEAD block operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// Key derivation (scrypt or HKDF) failed.
    KeyDerivation(String),
    /// AEAD encryption failed.
    EncryptionFailed,
    /// Authentication tag mismatch or truncated sealed blob.
    AuthFailed,
    /// Malformed encrypted path or invalid UTF-8 plaintext.
    InvalidCiphertext,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeyDerivation(msg) => write!(f, "key derivation failed: {msg}"),
            Self::EncryptionFailed => f.write_str("block encryption failed"),
            Self::AuthFailed => f.write_str("ciphertext authentication failed"),
            Self::InvalidCiphertext => f.write_str("invalid encrypted path or ciphertext"),
        }
    }
}

impl std::error::Error for CryptoError {}
