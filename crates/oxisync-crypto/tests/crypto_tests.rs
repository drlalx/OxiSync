//! Tests for `ReceiveEncrypted` key derivation, AES-256-SIV, and XChaCha20-Poly1305 blocks.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use oxisync_crypto::{
    aes256_siv_decrypt, aes256_siv_encrypt, decrypt_block, decrypt_path, derive_file_key,
    derive_folder_key_with_params, derive_password_token, encrypt_block, encrypt_block_with_nonce,
    encrypt_path,
};

#[test]
fn folder_file_keys_and_password_token_are_deterministic() {
    let k1 = derive_folder_key_with_params("hunter2", "docs", 4, 8, 1).unwrap();
    let k2 = derive_folder_key_with_params("hunter2", "docs", 4, 8, 1).unwrap();
    let k_other = derive_folder_key_with_params("hunter2", "photos", 4, 8, 1).unwrap();
    assert_eq!(k1.as_bytes(), k2.as_bytes());
    assert_ne!(k1.as_bytes(), k_other.as_bytes());

    let t1 = derive_password_token(&k1, "docs").unwrap();
    let t2 = derive_password_token(&k_other, "docs").unwrap();
    assert_ne!(t1, t2);
}

#[test]
fn aes256_siv_and_path_encoding_roundtrip_and_detect_tampering() {
    let key = [0x11u8; 64];
    let sealed = aes256_siv_encrypt(&key, &[b"header"], b"hello world siv");
    let opened = aes256_siv_decrypt(&key, &[b"header"], &sealed).unwrap();
    assert_eq!(opened, b"hello world siv");
    assert!(aes256_siv_decrypt(&key, &[b"wrong"], &sealed).is_err());

    let mut bad = sealed;
    bad[0] ^= 1;
    assert!(aes256_siv_decrypt(&key, &[b"header"], &bad).is_err());

    let fk = derive_folder_key_with_params("pw", "f1", 4, 8, 1).unwrap();
    let enc = encrypt_path(&fk, "sub/dir/report.pdf");
    assert!(enc.contains(".syncthing-enc/"));
    assert_eq!(enc, encrypt_path(&fk, "sub/dir/report.pdf")); // deterministic
    assert_eq!(decrypt_path(&fk, &enc).unwrap(), "sub/dir/report.pdf");

    let wrong_fk = derive_folder_key_with_params("wrong", "f1", 4, 8, 1).unwrap();
    assert!(decrypt_path(&wrong_fk, &enc).is_err());
}

#[test]
fn xchacha20_block_roundtrip_and_tamper_detection() {
    let fk = derive_folder_key_with_params("pw", "f1", 4, 8, 1).unwrap();
    let file_key = derive_file_key(&fk, "a/b.bin").unwrap();

    let sealed = encrypt_block(&file_key, b"secret block data").unwrap();
    assert_eq!(
        decrypt_block(&file_key, &sealed).unwrap(),
        b"secret block data"
    );

    let det = encrypt_block_with_nonce(&file_key, &[0x22; 24], b"abc").unwrap();
    assert_eq!(decrypt_block(&file_key, &det).unwrap(), b"abc");

    let mut tampered = sealed;
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(decrypt_block(&file_key, &tampered).is_err());
}
