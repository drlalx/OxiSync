//! RFC 5297 AES-256-SIV (AES-CMAC + S2V + AES-CTR) and Syncthing-compatible
//! deterministic encrypted filename/path encoding (`.syncthing-enc/`).

use aes::Aes256;
use aes::cipher::{Array, BlockCipherEncrypt, KeyInit};
use zeroize::Zeroizing;

use crate::CryptoError;
use crate::kdf::FolderKey;

/// Directory prefix used by Syncthing `ReceiveEncrypted` folders.
pub const ENCRYPTED_DIR_PREFIX: &str = ".syncthing-enc";

const BLOCK_SIZE: usize = 16;
const RB: u8 = 0x87;
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Expands a 32-byte [`FolderKey`] into the 64-byte AES-256-SIV key `(K1, K2)`
/// using deterministic key expansion (`SHA-256` domain-separated halves).
fn expand_siv_keys(folder_key: &FolderKey) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    use sha2::{Digest, Sha256};
    let mut h1 = Sha256::new();
    h1.update(b"oxisync-siv-mac-key");
    h1.update(folder_key.as_bytes());
    let d1 = h1.finalize();

    let mut h2 = Sha256::new();
    h2.update(b"oxisync-siv-ctr-key");
    h2.update(folder_key.as_bytes());
    let d2 = h2.finalize();

    let mut k1 = Zeroizing::new([0u8; 32]);
    let mut k2 = Zeroizing::new([0u8; 32]);
    k1.copy_from_slice(&d1);
    k2.copy_from_slice(&d2);
    (k1, k2)
}

/// Encrypts `plaintext` with RFC 5297 AES-256-SIV using a 64-byte key (`k1 || k2`).
/// Returns `SIV (16 bytes) || ciphertext`.
#[must_use]
pub fn aes256_siv_encrypt(key64: &[u8; 64], ad: &[&[u8]], plaintext: &[u8]) -> Vec<u8> {
    let mut k1 = [0u8; 32];
    let mut k2 = [0u8; 32];
    if let (Some(a), Some(b)) = (key64.get(..32), key64.get(32..)) {
        k1.copy_from_slice(a);
        k2.copy_from_slice(b);
    }
    let siv = s2v(&k1, ad, plaintext);
    let mut ct = plaintext.to_vec();
    aes256_ctr_xor(&k2, &siv, &mut ct);

    let mut out = Vec::with_capacity(BLOCK_SIZE + ct.len());
    out.extend_from_slice(&siv);
    out.extend_from_slice(&ct);
    out
}

/// Decrypts an RFC 5297 AES-256-SIV blob (`SIV (16 bytes) || ciphertext`).
///
/// # Errors
/// Returns [`CryptoError::AuthFailed`] if the input is shorter than 16 bytes or tag verification fails.
pub fn aes256_siv_decrypt(
    key64: &[u8; 64],
    ad: &[&[u8]],
    sealed: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let Some((siv_slice, ct)) = sealed.split_at_checked(BLOCK_SIZE) else {
        return Err(CryptoError::AuthFailed);
    };
    let mut siv = [0u8; BLOCK_SIZE];
    siv.copy_from_slice(siv_slice);

    let mut k1 = [0u8; 32];
    let mut k2 = [0u8; 32];
    if let (Some(a), Some(b)) = (key64.get(..32), key64.get(32..)) {
        k1.copy_from_slice(a);
        k2.copy_from_slice(b);
    }
    let mut pt = ct.to_vec();
    aes256_ctr_xor(&k2, &siv, &mut pt);
    let expected = s2v(&k1, ad, &pt);

    if ct_eq(&expected, &siv) {
        Ok(pt)
    } else {
        Err(CryptoError::AuthFailed)
    }
}

/// Encrypts a folder-relative plaintext path deterministically into Syncthing's
/// `.syncthing-enc/<AA>/<BBBB>...` layout.
#[must_use]
pub fn encrypt_path(folder_key: &FolderKey, rel_path: &str) -> String {
    let (k1, k2) = expand_siv_keys(folder_key);
    let mut key64 = Zeroizing::new([0u8; 64]);
    if let Some((a, b)) = key64.split_at_mut_checked(32) {
        a.copy_from_slice(k1.as_ref());
        b.copy_from_slice(k2.as_ref());
    }
    let sealed = aes256_siv_encrypt(&key64, &[b"path"], rel_path.as_bytes());
    let encoded = base32_encode_no_pad(&sealed);
    let (p0, rest0) = encoded
        .split_at_checked(1)
        .unwrap_or((encoded.as_str(), ""));
    let (p1, rest1) = rest0.split_at_checked(2).unwrap_or((rest0, ""));
    if rest1.is_empty() {
        format!("{p0}.{ENCRYPTED_DIR_PREFIX}/{p1}")
    } else {
        format!("{p0}.{ENCRYPTED_DIR_PREFIX}/{p1}/{rest1}")
    }
}

/// Decrypts an encrypted path produced by [`encrypt_path`].
///
/// # Errors
/// Returns [`CryptoError`] if the path layout, Base32, UTF-8, or SIV tag is invalid.
pub fn decrypt_path(folder_key: &FolderKey, enc_path: &str) -> Result<String, CryptoError> {
    let marker = format!(".{ENCRYPTED_DIR_PREFIX}/");
    let (prefix, rest) = enc_path
        .split_once(&marker)
        .ok_or(CryptoError::InvalidCiphertext)?;
    let mut b32 = String::with_capacity(enc_path.len());
    b32.push_str(prefix);
    for seg in rest.split('/') {
        b32.push_str(seg);
    }
    let sealed = base32_decode_no_pad(&b32)?;

    let (k1, k2) = expand_siv_keys(folder_key);
    let mut key64 = Zeroizing::new([0u8; 64]);
    if let Some((a, b)) = key64.split_at_mut_checked(32) {
        a.copy_from_slice(k1.as_ref());
        b.copy_from_slice(k2.as_ref());
    }
    let pt = aes256_siv_decrypt(&key64, &[b"path"], &sealed)?;
    String::from_utf8(pt).map_err(|_| CryptoError::InvalidCiphertext)
}

fn s2v(k1: &[u8; 32], ad: &[&[u8]], plaintext: &[u8]) -> [u8; BLOCK_SIZE] {
    let mut d = aes_cmac(k1, &[0u8; BLOCK_SIZE]);
    for &item in ad {
        d = xor_block(&dbl(&d), &aes_cmac(k1, item));
    }
    if plaintext.len() >= BLOCK_SIZE {
        let mut x = plaintext.to_vec();
        let start = x.len() - BLOCK_SIZE;
        if let Some(tail) = x.get_mut(start..) {
            for (slot, &db) in tail.iter_mut().zip(d.iter()) {
                *slot ^= db;
            }
        }
        aes_cmac(k1, &x)
    } else {
        let mut padded = [0u8; BLOCK_SIZE];
        if let Some(dst) = padded.get_mut(..plaintext.len()) {
            dst.copy_from_slice(plaintext);
        }
        if let Some(slot) = padded.get_mut(plaintext.len()) {
            *slot = 0x80;
        }
        let x = xor_block(&dbl(&d), &padded);
        aes_cmac(k1, &x)
    }
}

fn aes256_ctr_xor(k2: &[u8; 32], siv: &[u8; BLOCK_SIZE], buf: &mut [u8]) {
    let cipher = Aes256::new(&Array::from(*k2));
    let mut q = *siv;
    // RFC 5297 clears bit 31 and bit 63 of the 128-bit counter.
    q[8] &= 0x7F;
    q[12] &= 0x7F;

    let mut counter = u128::from_be_bytes(q);
    for chunk in buf.chunks_mut(BLOCK_SIZE) {
        let ctr_bytes = counter.to_be_bytes();
        let mut block = Array::from(ctr_bytes);
        cipher.encrypt_block(&mut block);
        for (b, ks) in chunk.iter_mut().zip(block.iter()) {
            *b ^= *ks;
        }
        counter = counter.wrapping_add(1);
    }
}

fn aes_cmac(key: &[u8; 32], msg: &[u8]) -> [u8; BLOCK_SIZE] {
    let cipher = Aes256::new(&Array::from(*key));
    let mut l_blk = Array::from([0u8; BLOCK_SIZE]);
    cipher.encrypt_block(&mut l_blk);
    let mut l = [0u8; BLOCK_SIZE];
    l.copy_from_slice(l_blk.as_slice());
    let k1 = dbl(&l);
    let k2 = dbl(&k1);

    let full_blocks = msg.len() / BLOCK_SIZE;
    let rem = msg.len() % BLOCK_SIZE;
    let (n, last_complete) = if msg.is_empty() {
        (1, false)
    } else if rem == 0 {
        (full_blocks, true)
    } else {
        (full_blocks + 1, false)
    };

    let mut x = [0u8; BLOCK_SIZE];
    for i in 0..(n - 1) {
        let start = i * BLOCK_SIZE;
        let mut blk = [0u8; BLOCK_SIZE];
        if let Some(src) = msg.get(start..start + BLOCK_SIZE) {
            blk.copy_from_slice(src);
        }
        let y = xor_block(&x, &blk);
        let mut out_blk = Array::from(y);
        cipher.encrypt_block(&mut out_blk);
        x.copy_from_slice(out_blk.as_slice());
    }

    let last_start = (n - 1) * BLOCK_SIZE;
    let tail = msg.get(last_start..).unwrap_or(&[]);
    let last = if last_complete {
        let mut blk = [0u8; BLOCK_SIZE];
        blk.copy_from_slice(tail);
        xor_block(&blk, &k1)
    } else {
        let mut padded = [0u8; BLOCK_SIZE];
        if let Some(dst) = padded.get_mut(..tail.len()) {
            dst.copy_from_slice(tail);
        }
        if let Some(slot) = padded.get_mut(tail.len()) {
            *slot = 0x80;
        }
        xor_block(&padded, &k2)
    };

    let y = xor_block(&x, &last);
    let mut out_blk = Array::from(y);
    cipher.encrypt_block(&mut out_blk);
    x.copy_from_slice(out_blk.as_slice());
    x
}

fn dbl(block: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
    let mut out = [0u8; BLOCK_SIZE];
    let mut carry = 0u8;
    for (dst, &b) in out.iter_mut().rev().zip(block.iter().rev()) {
        *dst = (b << 1) | carry;
        carry = b >> 7;
    }
    if carry != 0
        && let Some(last) = out.last_mut()
    {
        *last ^= RB;
    }
    out
}

fn xor_block(a: &[u8; BLOCK_SIZE], b: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
    let mut out = [0u8; BLOCK_SIZE];
    for ((dst, &x), &y) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
        *dst = x ^ y;
    }
    out
}

fn ct_eq(a: &[u8; BLOCK_SIZE], b: &[u8; BLOCK_SIZE]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn base32_encode_no_pad(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buf >> bits) & 0x1F) as usize;
            if let Some(&ch) = BASE32_ALPHABET.get(idx) {
                out.push(ch as char);
            }
        }
    }
    if bits > 0 {
        let idx = ((buf << (5 - bits)) & 0x1F) as usize;
        if let Some(&ch) = BASE32_ALPHABET.get(idx) {
            out.push(ch as char);
        }
    }
    out
}

fn base32_decode_no_pad(s: &str) -> Result<Vec<u8>, CryptoError> {
    let mut out = Vec::with_capacity((s.len() * 5) / 8);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        let val = match b.to_ascii_uppercase() {
            b'A'..=b'Z' => b.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => 26 + (b - b'2'),
            _ => return Err(CryptoError::InvalidCiphertext),
        };
        buf = (buf << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
            buf &= (1u32 << bits).saturating_sub(1);
        }
    }
    Ok(out)
}
