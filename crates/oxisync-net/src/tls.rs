//! Syncthing mutual-TLS configuration (`ALPN: bep/1.0`) with SHA-256 Device ID pinning.

use std::path::Path;
use std::sync::Arc;

use oxisync_identity::{DeviceId, extract_first_pem_block};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
#[allow(deprecated)]
use rustls::crypto::ring::default_provider;
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer,
    ServerName, UnixTime,
};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, Error as TlsError, ServerConfig,
    SignatureScheme,
};

use crate::NetError;

/// Mandatory ALPN protocol identifier for Syncthing Block Exchange Protocol.
pub const BEP_ALPN: &[u8] = b"bep/1.0";

/// Parsed device X.509 certificate, private key, and derived [`DeviceId`].
pub struct TlsIdentity {
    /// DER-encoded leaf certificate.
    pub cert: CertificateDer<'static>,
    /// DER-encoded private key (PKCS#8, SEC1 EC, or PKCS#1 RSA).
    pub key: PrivateKeyDer<'static>,
    /// Derived Syncthing Device ID.
    pub device_id: DeviceId,
}

impl std::fmt::Debug for TlsIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsIdentity")
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl TlsIdentity {
    /// Loads a certificate and private key from PEM strings (compatible with
    /// Syncthing's `cert.pem` and `key.pem`).
    ///
    /// # Errors
    /// Returns [`NetError`] if the PEM blocks are missing or invalid.
    pub fn from_pem(cert_pem: &str, key_pem: &str) -> Result<Self, NetError> {
        let cert_der = extract_first_pem_block(cert_pem, "CERTIFICATE")?;
        let device_id = DeviceId::from_cert_der(&cert_der);
        let key = parse_private_key_pem(key_pem)?;
        Ok(Self {
            cert: CertificateDer::from(cert_der),
            key,
            device_id,
        })
    }

    /// Clones the underlying private key DER handle for TLS configuration builders.
    #[must_use]
    pub fn clone_key(&self) -> PrivateKeyDer<'static> {
        self.key.clone_key()
    }

    /// Generates a new self-signed ECDSA P-256 certificate and PKCS#8 private key
    /// compatible with Syncthing's `cert.pem`/`key.pem` format.
    ///
    /// # Errors
    /// Returns [`NetError`] if key generation, signing, or PEM parsing fails.
    pub fn generate_self_signed(common_name: &str) -> Result<(String, String, Self), NetError> {
        let (cert_pem, key_pem) = crate::certgen::generate_self_signed_pem(common_name)?;
        let identity = Self::from_pem(&cert_pem, &key_pem)?;
        Ok((cert_pem, key_pem, identity))
    }

    /// Loads `cert_path` and `key_path` if both exist, otherwise generates a new
    /// self-signed identity, saves both PEM files (restricting `key_path` to `0600`
    /// on Unix), and returns the loaded [`TlsIdentity`].
    ///
    /// # Errors
    /// Returns [`NetError`] on I/O, key generation, or PEM parsing failure.
    pub fn load_or_generate(cert_path: &Path, key_path: &Path) -> Result<Self, NetError> {
        if cert_path.exists() && key_path.exists() {
            let cert_pem = std::fs::read_to_string(cert_path)?;
            let key_pem = std::fs::read_to_string(key_path)?;
            return Self::from_pem(&cert_pem, &key_pem);
        }
        if let Some(parent) = cert_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        if let Some(parent) = key_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let (cert_pem, key_pem, identity) = Self::generate_self_signed("syncthing")?;
        std::fs::write(cert_path, cert_pem.as_bytes())?;
        std::fs::write(key_path, key_pem.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(identity)
    }
}

fn parse_private_key_pem(pem_text: &str) -> Result<PrivateKeyDer<'static>, NetError> {
    if let Ok(der) = extract_first_pem_block(pem_text, "PRIVATE KEY") {
        return Ok(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der)));
    }
    if let Ok(der) = extract_first_pem_block(pem_text, "EC PRIVATE KEY") {
        return Ok(PrivateKeyDer::Sec1(PrivateSec1KeyDer::from(der)));
    }
    if let Ok(der) = extract_first_pem_block(pem_text, "RSA PRIVATE KEY") {
        return Ok(PrivateKeyDer::Pkcs1(PrivatePkcs1KeyDer::from(der)));
    }
    Err(NetError::InvalidKey(
        "no supported PRIVATE KEY / EC PRIVATE KEY / RSA PRIVATE KEY block found",
    ))
}

#[derive(Debug)]
struct DeviceIdServerVerifier {
    expected: DeviceId,
    supported: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for DeviceIdServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let actual = DeviceId::from_cert_der(end_entity.as_ref());
        if actual == self.expected {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::General(format!(
                "device ID mismatch: expected {}, got {actual}",
                self.expected
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

#[derive(Debug)]
struct DeviceIdClientVerifier {
    allowed: Option<Vec<DeviceId>>,
    supported: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for DeviceIdClientVerifier {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, TlsError> {
        let actual = DeviceId::from_cert_der(end_entity.as_ref());
        if let Some(allowlist) = &self.allowed
            && !allowlist.contains(&actual)
        {
            return Err(TlsError::General(format!(
                "client device ID not allowed: {actual}"
            )));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

#[allow(deprecated)]
fn ring_provider() -> Arc<CryptoProvider> {
    Arc::new(default_provider())
}

/// Builds a rustls [`ClientConfig`] pinning the remote server to `expected_peer`
/// and advertising ALPN `bep/1.0`.
///
/// # Errors
/// Returns [`NetError::Tls`] if rustls rejects the identity or configuration.
pub fn build_client_config(
    identity: &TlsIdentity,
    expected_peer: DeviceId,
) -> Result<Arc<ClientConfig>, NetError> {
    let provider = ring_provider();
    let verifier = Arc::new(DeviceIdServerVerifier {
        expected: expected_peer,
        supported: provider.signature_verification_algorithms,
    });
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| NetError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(vec![identity.cert.clone()], identity.clone_key())
        .map_err(|e| NetError::Tls(e.to_string()))?;
    cfg.alpn_protocols = vec![BEP_ALPN.to_vec()];
    Ok(Arc::new(cfg))
}

/// Builds a rustls [`ServerConfig`] requiring mutual TLS client certificates
/// (optionally filtered by `allowed_peers`) and negotiating ALPN `bep/1.0`.
///
/// # Errors
/// Returns [`NetError::Tls`] if rustls rejects the identity or configuration.
pub fn build_server_config(
    identity: &TlsIdentity,
    allowed_peers: Option<Vec<DeviceId>>,
) -> Result<Arc<ServerConfig>, NetError> {
    let provider = ring_provider();
    let verifier = Arc::new(DeviceIdClientVerifier {
        allowed: allowed_peers,
        supported: provider.signature_verification_algorithms,
    });
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| NetError::Tls(e.to_string()))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![identity.cert.clone()], identity.clone_key())
        .map_err(|e| NetError::Tls(e.to_string()))?;
    cfg.alpn_protocols = vec![BEP_ALPN.to_vec()];
    Ok(Arc::new(cfg))
}
