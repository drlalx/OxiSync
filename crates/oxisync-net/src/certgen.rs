//! Self-signed X.509v3 ECDSA P-256 certificate generator for Syncthing/OxiSync.
//!
//! Uses `ring` (already transitive via `rustls`) and a minimal panic-free
//! ASN.1 DER + PEM encoder so zero extra dependencies are added.

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

use crate::NetError;

const OID_ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const OID_COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];
const OID_SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1D, 0x11];
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];
const OID_EKU_SERVER_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const OID_EKU_CLIENT_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Generates a Syncthing-compatible self-signed X.509v3 certificate and PKCS#8
/// private key as `(cert_pem, key_pem)`.
///
/// # Errors
/// Returns [`NetError::Tls`] if the OS RNG or ECDSA key generation fails.
pub fn generate_self_signed_pem(common_name: &str) -> Result<(String, String), NetError> {
    let cn = if common_name.is_empty() {
        "syncthing"
    } else {
        common_name
    };
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
        .map_err(|_| NetError::Tls("failed to generate ECDSA P-256 keypair".to_owned()))?;
    let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
        .map_err(|_| NetError::Tls("failed to parse generated PKCS#8 keypair".to_owned()))?;

    let mut serial = [0u8; 8];
    rng.fill(&mut serial)
        .map_err(|_| NetError::Tls("failed to generate certificate serial".to_owned()))?;
    // Ensure positive non-zero DER INTEGER (high bit cleared).
    if let Some(first) = serial.first_mut() {
        *first &= 0x7F;
        if *first == 0 {
            *first = 1;
        }
    }

    let tbs = build_tbs_certificate(&serial, cn, key_pair.public_key().as_ref());
    let sig = key_pair
        .sign(&rng, &tbs)
        .map_err(|_| NetError::Tls("failed to sign self-signed certificate".to_owned()))?;

    let sig_alg = der_sequence(&der_oid(OID_ECDSA_SHA256));
    let mut cert_body = Vec::with_capacity(tbs.len() + sig_alg.len() + sig.as_ref().len() + 16);
    cert_body.extend_from_slice(&tbs);
    cert_body.extend_from_slice(&sig_alg);
    cert_body.extend_from_slice(&der_bit_string(sig.as_ref(), 0));
    let cert_der = der_sequence(&cert_body);

    let cert_pem = encode_pem("CERTIFICATE", &cert_der);
    let key_pem = encode_pem("PRIVATE KEY", pkcs8.as_ref());
    Ok((cert_pem, key_pem))
}

fn build_tbs_certificate(serial: &[u8], cn: &str, pub_key: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(256);

    // [0] EXPLICIT version = v3 (2)
    body.extend_from_slice(&der_tlv(0xA0, &der_integer(&[2])));
    // serialNumber
    body.extend_from_slice(&der_integer(serial));
    // signature AlgorithmIdentifier (ecdsa-with-SHA256, no params per RFC 5754)
    body.extend_from_slice(&der_sequence(&der_oid(OID_ECDSA_SHA256)));

    // issuer & subject: CN=<cn>
    let mut cn_attr = der_oid(OID_COMMON_NAME);
    cn_attr.extend_from_slice(&der_tlv(0x0C, cn.as_bytes()));
    let rdn = der_tlv(0x31, &der_sequence(&cn_attr));
    let name = der_sequence(&rdn);
    body.extend_from_slice(&name);

    // validity: UTCTime 2025-01-01..GeneralizedTime 2099-12-31 (RFC 5280 §4.1.2.5)
    let mut validity = der_tlv(0x17, b"250101000000Z");
    validity.extend_from_slice(&der_tlv(0x18, b"20991231235959Z"));
    body.extend_from_slice(&der_sequence(&validity));

    // subject
    body.extend_from_slice(&name);

    // subjectPublicKeyInfo
    let mut ec_alg = der_oid(OID_EC_PUBLIC_KEY);
    ec_alg.extend_from_slice(&der_oid(OID_PRIME256V1));
    let mut spki = der_sequence(&ec_alg);
    spki.extend_from_slice(&der_bit_string(pub_key, 0));
    body.extend_from_slice(&der_sequence(&spki));

    // [3] EXPLICIT extensions
    let mut exts = Vec::with_capacity(128);
    // BasicConstraints (critical, CA:FALSE)
    exts.extend_from_slice(&der_extension(
        OID_BASIC_CONSTRAINTS,
        true,
        &der_sequence(&[]),
    ));
    // KeyUsage (critical, digitalSignature | keyEncipherment)
    exts.extend_from_slice(&der_extension(
        OID_KEY_USAGE,
        true,
        &der_bit_string(&[0xA0], 5),
    ));
    // ExtKeyUsage (serverAuth, clientAuth)
    let mut eku = der_oid(OID_EKU_SERVER_AUTH);
    eku.extend_from_slice(&der_oid(OID_EKU_CLIENT_AUTH));
    exts.extend_from_slice(&der_extension(
        OID_EXT_KEY_USAGE,
        false,
        &der_sequence(&eku),
    ));
    // SubjectAltName (dNSName = cn)
    let san = der_sequence(&der_tlv(0x82, cn.as_bytes()));
    exts.extend_from_slice(&der_extension(OID_SUBJECT_ALT_NAME, false, &san));

    body.extend_from_slice(&der_tlv(0xA3, &der_sequence(&exts)));
    der_sequence(&body)
}

fn der_extension(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut body = der_oid(oid);
    if critical {
        body.extend_from_slice(&der_tlv(0x01, &[0xFF]));
    }
    body.extend_from_slice(&der_tlv(0x04, value));
    der_sequence(&body)
}

fn der_sequence(content: &[u8]) -> Vec<u8> {
    der_tlv(0x30, content)
}

fn der_oid(encoded: &[u8]) -> Vec<u8> {
    der_tlv(0x06, encoded)
}

fn der_integer(bytes: &[u8]) -> Vec<u8> {
    let mut val = Vec::with_capacity(bytes.len() + 1);
    let mut start = 0usize;
    while start + 1 < bytes.len() && bytes.get(start) == Some(&0) {
        start += 1;
    }
    let slice = bytes.get(start..).unwrap_or(bytes);
    if slice.first().is_some_and(|b| b & 0x80 != 0) {
        val.push(0);
    }
    val.extend_from_slice(slice);
    der_tlv(0x02, &val)
}

fn der_bit_string(bytes: &[u8], unused_bits: u8) -> Vec<u8> {
    let mut val = Vec::with_capacity(bytes.len() + 1);
    val.push(unused_bits);
    val.extend_from_slice(bytes);
    der_tlv(0x03, &val)
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let len = content.len();
    let mut out = Vec::with_capacity(len + 5);
    out.push(tag);
    if len < 128 {
        out.push(u8::try_from(len).unwrap_or(0));
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(u8::try_from(len).unwrap_or(0));
    } else {
        out.push(0x82);
        let hi = u8::try_from((len >> 8) & 0xFF).unwrap_or(0);
        let lo = u8::try_from(len & 0xFF).unwrap_or(0);
        out.push(hi);
        out.push(lo);
    }
    out.extend_from_slice(content);
    out
}

fn encode_pem(label: &str, data: &[u8]) -> String {
    let b64 = encode_base64(data);
    let mut out = String::with_capacity(b64.len() + 64 + label.len() * 2);
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
    out
}

fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = usize::from(*chunk.first().unwrap_or(&0));
        let b1 = usize::from(*chunk.get(1).unwrap_or(&0));
        let b2 = usize::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;

        let idx = [
            (n >> 18) & 0x3F,
            (n >> 12) & 0x3F,
            (n >> 6) & 0x3F,
            n & 0x3F,
        ];
        for (pos, &i) in idx.iter().enumerate() {
            if pos <= chunk.len() {
                let ch = BASE64_TABLE.get(i).copied().unwrap_or(b'A');
                out.push(char::from(ch));
            } else {
                out.push('=');
            }
        }
    }
    out
}
