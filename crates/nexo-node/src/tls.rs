//! HTTPS für die Node-API mit selbst erzeugtem Zertifikat.
//!
//! Das Panel vertraut nicht einer Zertifizierungsstelle, sondern genau diesem Zertifikat
//! (Fingerprint-Pinning, wie bei SSH). Dadurch braucht ein Node keine Domain und keinen
//! Let's-Encrypt-Prozess, und ein Angreifer kann sich nicht dazwischenschalten.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
}

/// Lädt Zertifikat/Schlüssel aus `dir` oder erzeugt sie beim ersten Start.
pub fn ensure(dir: &Path) -> Result<TlsFiles> {
    let files = TlsFiles {
        cert: dir.join("cert.pem"),
        key: dir.join("key.pem"),
    };
    if files.cert.exists() && files.key.exists() {
        return Ok(files);
    }
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let mut params = rcgen::CertificateParams::new(vec!["nexoforge-node".to_string()])?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "NexoraGamePanel Node");
    params.not_before = rcgen::date_time_ymd(2025, 1, 1);
    params.not_after = rcgen::date_time_ymd(2125, 1, 1);
    let key = rcgen::KeyPair::generate()?;
    let cert = params.self_signed(&key)?;
    std::fs::write(&files.key, key.serialize_pem())?;
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o600))?;
    std::fs::write(&files.cert, cert.pem())?;
    tracing::info!("TLS-Zertifikat erzeugt: {}", files.cert.display());
    Ok(files)
}

/// SHA-256-Fingerprint des Zertifikats im Format `AB:CD:…`.
pub fn fingerprint(cert_pem: &Path) -> Result<String> {
    let pem = std::fs::read_to_string(cert_pem).with_context(|| cert_pem.display().to_string())?;
    let der = pem_to_der(&pem).context("Zertifikat nicht lesbar")?;
    Ok(format_fingerprint(&Sha256::digest(der)))
}

pub fn format_fingerprint(hash: &[u8]) -> String {
    hash.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn pem_to_der(pem: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let body: String = pem
        .lines()
        .skip_while(|l| !l.starts_with("-----BEGIN CERTIFICATE"))
        .skip(1)
        .take_while(|l| !l.starts_with("-----END"))
        .collect();
    base64::engine::general_purpose::STANDARD.decode(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_stable_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let files = ensure(dir.path()).unwrap();
        let a = fingerprint(&files.cert).unwrap();
        ensure(dir.path()).unwrap(); // zweiter Aufruf darf nichts neu erzeugen
        assert_eq!(a, fingerprint(&files.cert).unwrap());
        assert_eq!(a.len(), 32 * 3 - 1);
        assert_eq!(
            std::fs::metadata(&files.key).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
