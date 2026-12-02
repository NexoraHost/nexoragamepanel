//! TLS-Verbindungen zu Nodes mit Fingerprint-Pinning.
//!
//! Nodes nutzen selbst erzeugte Zertifikate. Das Panel akzeptiert ausschließlich das
//! Zertifikat, dessen SHA-256-Fingerprint beim Verbinden des Nodes hinterlegt wurde –
//! keine Zertifizierungsstelle kann ein gültiges Ersatzzertifikat ausstellen.

use anyhow::{bail, Result};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider},
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, SignatureScheme,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Normalisiert einen Fingerprint (`ab:cd…`, `ABCD…`) auf 32 Bytes.
pub fn parse_fingerprint(input: &str) -> Result<[u8; 32]> {
    let hex_str: String = input.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex_str.len() != 64 || input.chars().any(|c| !c.is_ascii_hexdigit() && c != ':' && !c.is_whitespace()) {
        bail!("Fingerprint muss ein SHA-256-Wert sein (64 Hex-Zeichen, z. B. AB:CD:…)");
    }
    let mut out = [0u8; 32];
    hex::decode_to_slice(hex_str, &mut out)?;
    Ok(out)
}

pub fn format_fingerprint(fp: &[u8; 32]) -> String {
    fp.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[derive(Debug)]
struct PinnedVerifier {
    fingerprint: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if Sha256::digest(end_entity.as_ref()).as_slice() == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("Zertifikat-Fingerprint des Nodes stimmt nicht überein".into()))
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// rustls-Konfiguration, die nur das Zertifikat mit diesem Fingerprint akzeptiert.
pub fn client_config(fingerprint: [u8; 32]) -> Result<ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier { fingerprint, provider }))
        .with_no_client_auth())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fingerprints() {
        let fp = "AB:".repeat(31) + "AB";
        assert_eq!(parse_fingerprint(&fp).unwrap(), [0xAB; 32]);
        assert_eq!(parse_fingerprint(&"ab".repeat(32)).unwrap(), [0xAB; 32]);
        assert!(parse_fingerprint("AB:CD").is_err());
        assert!(parse_fingerprint(&("zz".to_string() + &"ab".repeat(31))).is_err());
        assert_eq!(format_fingerprint(&[0xAB; 32]), fp);
    }
}
