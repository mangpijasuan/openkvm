use std::sync::Arc;

use anyhow::{Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error as TlsError, SignatureScheme};
use sha2::{Digest, Sha256};

/// Self-signed TLS 1.3 identity generated for an OpenKVM host.
pub struct Identity {
    pub cert_der: CertificateDer<'static>,
    pub key_der: PrivateKeyDer<'static>,
    pub fingerprint: String,
}

/// Installs the `ring` crypto provider for rustls (idempotent).
pub fn init_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Computes a colon-separated uppercase SHA-256 fingerprint for a DER certificate.
pub fn cert_fingerprint(cert_der: &[u8]) -> String {
    let hash = Sha256::digest(cert_der);
    hash.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Generates a fresh self-signed certificate for local LAN pairing.
pub fn generate_self_signed_identity(hostname: &str) -> Result<Identity> {
    let subject_alt_names = vec![hostname.to_owned(), "localhost".to_owned()];
    let certified = rcgen::generate_simple_self_signed(subject_alt_names)
        .context("failed to generate self-signed TLS certificate")?;
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        certified.key_pair.serialize_der(),
    ));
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
}

impl FingerprintVerifier {
    /// Pins the server to an exact colon-separated SHA-256 fingerprint.
    pub fn pinned(fingerprint: String) -> Arc<Self> {
        Arc::new(Self {
            expected_fingerprint: Some(fingerprint.trim().to_ascii_uppercase()),
        })
    }

    /// Accepts any self-signed certificate (for local lab testing only).
    pub fn insecure_skip_verify() -> Arc<Self> {
        Arc::new(Self {
            expected_fingerprint: None,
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
            if &actual != expected {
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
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
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
