use std::sync::Arc;

use anyhow::{bail, Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error as TlsError, SignatureScheme};
use sha2::{Digest, Sha256};

/// Self-signed TLS 1.3 identity generated for an OpenKVM host.
pub struct Identity {
    pub cert_der: CertificateDer<'static>,
    pub key_der: PrivateKeyDer<'static>,
    pub fingerprint: String,
}

/// Returns the `ring` crypto provider used across OpenKVM.
///
/// We intentionally keep `ring` (instead of `aws-lc-rs`) so cross-platform builds do not require
/// CMake/NASM toolchains; OpenKVM authenticates peers via pinned SHA-256 cert fingerprints.
#[allow(deprecated)]
pub(crate) fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Installs the `ring` crypto provider for rustls (idempotent).
pub fn init_crypto_provider() {
    let _ = Arc::unwrap_or_clone(crypto_provider()).install_default();
}

/// Computes a colon-separated uppercase SHA-256 fingerprint for a DER certificate.
pub fn cert_fingerprint(cert_der: &[u8]) -> String {
    let hash = Sha256::digest(cert_der);
    hash.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Validates and normalizes a SHA-256 certificate fingerprint into canonical uppercase
/// colon-separated form (`XX:XX:...`, 32 bytes / 64 hex digits).
///
/// Accepts optional colons and surrounding whitespace in either hex case.
pub fn normalize_fingerprint(input: &str) -> Result<String> {
    let hex: String = input.trim().chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!(
            "invalid SHA-256 fingerprint: expected 64 hex characters (optionally colon-separated)"
        );
    }
    let upper = hex.to_ascii_uppercase();
    let pairs: Vec<&str> = (0..upper.len())
        .step_by(2)
        .map(|i| &upper[i..i + 2])
        .collect();
    Ok(pairs.join(":"))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Generates a fresh self-signed certificate for local LAN pairing.
pub fn generate_self_signed_identity(hostname: &str) -> Result<Identity> {
    let mut subject_alt_names = vec![hostname.to_owned()];
    if !hostname.eq_ignore_ascii_case("localhost") {
        subject_alt_names.push("localhost".to_owned());
    }
    let certified = rcgen::generate_simple_self_signed(subject_alt_names)
        .context("failed to generate self-signed TLS certificate")?;
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
    let fingerprint = cert_fingerprint(cert_der.as_ref());
    Ok(Identity {
        cert_der,
        key_der,
        fingerprint,
    })
}

/// Custom TLS 1.3 certificate verifier supporting SHA-256 fingerprint pinning.
#[derive(Debug)]
pub struct FingerprintVerifier {
    expected_fingerprint: Option<String>,
    provider: Arc<CryptoProvider>,
}

impl FingerprintVerifier {
    /// Pins the server to an exact colon-separated SHA-256 fingerprint.
    pub fn pinned(fingerprint: String) -> Arc<Self> {
        let normalized = normalize_fingerprint(&fingerprint)
            .unwrap_or_else(|_| fingerprint.trim().to_ascii_uppercase());
        Arc::new(Self {
            expected_fingerprint: Some(normalized),
            provider: crypto_provider(),
        })
    }

    /// Accepts any self-signed certificate (for local lab testing only).
    pub fn insecure_skip_verify() -> Arc<Self> {
        Arc::new(Self {
            expected_fingerprint: None,
            provider: crypto_provider(),
        })
    }
}

impl ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        if let Some(expected) = &self.expected_fingerprint {
            let actual = cert_fingerprint(end_entity.as_ref());
            if !constant_time_eq(actual.as_bytes(), expected.as_bytes()) {
                return Err(TlsError::General(format!(
                    "certificate fingerprint mismatch: expected {expected}, got {actual}"
                )));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_fingerprint_accepts_canonical_and_unseparated_hex() {
        let id = generate_self_signed_identity("localhost").unwrap();
        let canonical = id.fingerprint;
        assert_eq!(normalize_fingerprint(&canonical).unwrap(), canonical);
        let lower = canonical.to_ascii_lowercase();
        assert_eq!(
            normalize_fingerprint(&format!("  {lower}  ")).unwrap(),
            canonical
        );
        let compact = canonical.replace(':', "");
        assert_eq!(normalize_fingerprint(&compact).unwrap(), canonical);
    }

    #[test]
    fn normalize_fingerprint_rejects_invalid_inputs() {
        assert!(normalize_fingerprint("").is_err());
        assert!(normalize_fingerprint("AA:BB:CC").is_err());
        assert!(normalize_fingerprint(&"ZZ".repeat(32)).is_err());
        assert!(normalize_fingerprint(&"AA".repeat(33)).is_err());
    }

    #[test]
    fn constant_time_eq_works() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }
}
