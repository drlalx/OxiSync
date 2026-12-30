//! Golden-vector, validation, PEM, QR, and live Syncthing interop tests for `oxisync-identity`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::process::Command;

use oxisync_identity::{DeviceId, IdentityError, extract_first_pem_block};

const GOLDEN_SHA256_HEX: &str = "AE7133FC6F9B2DD7CE14C9C0772705DCE759554CC6C0F33DEE3DBD9F76C8D291";
const GOLDEN_DEVICE_ID: &str = "VZYTH7D-PTMW5PH-TQUZHAH-OJYF3TS-TVSVKMY-3APGPPD-OHW6Z65-WI2KIQK";

fn decode_hex(hex: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = &hex[i * 2..i * 2 + 2];
        *slot = u8::from_str_radix(pair, 16).unwrap();
    }
    out
}

#[test]
fn golden_vector_matches_syncthing_v1_27_2() {
    let id = DeviceId::from_bytes(decode_hex(GOLDEN_SHA256_HEX));
    assert_eq!(id.to_canonical_string(), GOLDEN_DEVICE_ID);
    assert_eq!(id.short_id(), "VZYTH7D");
    assert_eq!(DeviceId::parse(GOLDEN_DEVICE_ID).unwrap(), id);
    assert_eq!(
        DeviceId::parse(&GOLDEN_DEVICE_ID.to_ascii_lowercase().replace('-', "")).unwrap(),
        id
    );
}

#[test]
fn parses_52_char_id_without_check_digits() {
    let id = DeviceId::from_bytes(decode_hex(GOLDEN_SHA256_HEX));
    let raw_56: String = GOLDEN_DEVICE_ID.chars().filter(|c| *c != '-').collect();
    let mut b32_52 = String::with_capacity(52);
    for (idx, ch) in raw_56.chars().enumerate() {
        if idx % 14 != 13 {
            b32_52.push(ch);
        }
    }
    assert_eq!(b32_52.len(), 52);
    assert_eq!(DeviceId::parse(&b32_52).unwrap(), id);
}

#[test]
fn detects_every_single_character_corruption() {
    let chars: Vec<char> = GOLDEN_DEVICE_ID.chars().collect();
    for (idx, &orig) in chars.iter().enumerate() {
        if orig == '-' {
            continue;
        }
        let replacement = if orig == 'A' { 'B' } else { 'A' };
        let mut mutated = chars.clone();
        mutated[idx] = replacement;
        let candidate: String = mutated.into_iter().collect();
        assert!(
            matches!(
                DeviceId::parse(&candidate),
                Err(IdentityError::InvalidCheckDigit { .. } | IdentityError::NonZeroPaddingBits)
            ),
            "corruption at index {idx} ({orig} -> {replacement}) was not detected: {candidate}"
        );
    }
}

#[test]
fn rejects_invalid_characters_and_lengths() {
    assert!(matches!(
        DeviceId::parse("TOO-SHORT"),
        Err(IdentityError::InvalidLength(_))
    ));
    assert!(matches!(
        DeviceId::parse(&GOLDEN_DEVICE_ID.replace('A', "0")),
        Err(IdentityError::InvalidCharacter('0'))
    ));
}

#[test]
fn extracts_pem_and_rejects_bad_inputs() {
    let pem = "\
-----BEGIN CERTIFICATE-----
AQIDBA==
-----END CERTIFICATE-----
";
    assert_eq!(
        extract_first_pem_block(pem, "CERTIFICATE").unwrap(),
        vec![1, 2, 3, 4]
    );
    assert!(matches!(
        extract_first_pem_block(pem, "PRIVATE KEY"),
        Err(IdentityError::PemBlockNotFound(_))
    ));
    let bad = "-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----\n";
    assert!(matches!(
        extract_first_pem_block(bad, "CERTIFICATE"),
        Err(IdentityError::InvalidBase64)
    ));
}

#[test]
fn generates_qr_matrix_for_device_id() {
    let id = DeviceId::from_bytes(decode_hex(GOLDEN_SHA256_HEX));
    let qr = id.to_qr_matrix().unwrap();
    assert!(qr.size() >= 21);
    assert!(!qr.get(qr.size(), 0));
    let ascii = qr.to_ascii();
    assert!(ascii.contains("##"));
    assert!(ascii.contains("  "));
}

#[test]
fn matches_live_syncthing_generate_if_installed() {
    let has_syncthing = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_syncthing {
        return;
    }

    let dir = std::env::temp_dir().join(format!("oxisync-id-interop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let gen_out = Command::new("syncthing")
        .args(["generate", "--home"])
        .arg(&dir)
        .arg("--no-default-folder")
        .output()
        .unwrap();
    assert!(gen_out.status.success(), "syncthing generate failed");

    let expected_out = Command::new("syncthing")
        .args(["--device-id", "--home"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        expected_out.status.success(),
        "syncthing --device-id failed"
    );
    let expected = String::from_utf8(expected_out.stdout)
        .unwrap()
        .trim()
        .to_owned();

    let cert_pem = std::fs::read_to_string(dir.join("cert.pem")).unwrap();
    let computed = DeviceId::from_cert_pem(&cert_pem)
        .unwrap()
        .to_canonical_string();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(computed, expected);
}
