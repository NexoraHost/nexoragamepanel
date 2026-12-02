//! Zufalls-Tokens, Hashes und Verschlüsselung von Geheimnissen in der Datenbank.

use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub const FILE_MAGIC: &[u8] = b"NXENC1";

pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    B64.encode(buf)
}

pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// Verschlüsselt kleine Geheimnisse (z. B. Node-Tokens) mit dem App-Schlüssel.
#[derive(Clone)]
pub struct SecretBox {
    cipher: XChaCha20Poly1305,
    key: [u8; 32],
}

impl SecretBox {
    pub fn from_hex(key_hex: &str) -> Result<Self> {
        let key = hex::decode(key_hex.trim()).map_err(|_| anyhow!("PANEL_APP_KEY ist kein Hex"))?;
        if key.len() != 32 {
            bail!("PANEL_APP_KEY muss 32 Bytes (64 Hex-Zeichen) lang sein");
        }
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| anyhow!("ungültiger Schlüssel"))?;
        Ok(Self { cipher, key: key.try_into().map_err(|_| anyhow!("ungültiger Schlüssel"))? })
    }

    /// Leitet einen zweckgebundenen Schlüssel ab (HMAC-SHA256 über den Zweck), damit der
    /// App-Schlüssel nie direkt für Signaturen verwendet wird.
    pub fn derive_key(&self, purpose: &[u8]) -> [u8; 32] {
        use hmac::{Hmac, Mac};
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&self.key).expect("HMAC-Schlüssel");
        m.update(purpose);
        m.finalize().into_bytes().into()
    }

    pub fn encrypt(&self, plain: &str) -> Result<String> {
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ct = self.cipher.encrypt(XNonce::from_slice(&nonce), plain.as_bytes()).map_err(|_| anyhow!("Verschlüsselung fehlgeschlagen"))?;
        Ok(format!("v1.{}.{}", B64.encode(nonce), B64.encode(ct)))
    }

    /// Ganze Datei verschlüsseln (z. B. Datenbank-Sicherung für externen Speicher):
    /// „NXENC1“ + 24 Byte Nonce + Chiffrat, mit eigenem, vom App-Schlüssel abgeleiteten Schlüssel.
    pub fn seal_file(&self, data: &[u8]) -> Result<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new_from_slice(&self.derive_key(b"nexoforge-file-v1")).map_err(|_| anyhow!("ungültiger Schlüssel"))?;
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ct = cipher.encrypt(XNonce::from_slice(&nonce), data).map_err(|_| anyhow!("Verschlüsselung fehlgeschlagen"))?;
        let mut out = Vec::with_capacity(FILE_MAGIC.len() + 24 + ct.len());
        out.extend_from_slice(FILE_MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn open_file(&self, data: &[u8]) -> Result<Vec<u8>> {
        let rest = data.strip_prefix(FILE_MAGIC).ok_or_else(|| anyhow!("keine verschlüsselte NexoraGamePanel-Datei"))?;
        anyhow::ensure!(rest.len() > 24, "Datei zu kurz");
        let cipher = XChaCha20Poly1305::new_from_slice(&self.derive_key(b"nexoforge-file-v1")).map_err(|_| anyhow!("ungültiger Schlüssel"))?;
        cipher.decrypt(XNonce::from_slice(&rest[..24]), &rest[24..]).map_err(|_| anyhow!("Entschlüsselung fehlgeschlagen – falscher PANEL_APP_KEY oder beschädigte Datei"))
    }

    pub fn decrypt(&self, sealed: &str) -> Result<String> {
        let mut parts = sealed.split('.');
        let (Some("v1"), Some(n), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            bail!("unbekanntes Format");
        };
        let nonce = B64.decode(n)?;
        if nonce.len() != 24 {
            bail!("ungültige Nonce");
        }
        let plain = self.cipher.decrypt(XNonce::from_slice(&nonce), B64.decode(c)?.as_ref()).map_err(|_| anyhow!("Entschlüsselung fehlgeschlagen"))?;
        Ok(String::from_utf8(plain)?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_roundtrip() {
        let b = super::SecretBox::from_hex(&"ab".repeat(32)).unwrap();
        let sealed = b.seal_file(b"PGDMP data").unwrap();
        assert!(sealed.starts_with(super::FILE_MAGIC) && !sealed.windows(5).any(|w| w == b"PGDMP"));
        assert_eq!(b.open_file(&sealed).unwrap(), b"PGDMP data");
        let other = super::SecretBox::from_hex(&"cd".repeat(32)).unwrap();
        assert!(other.open_file(&sealed).is_err());
    }

    use super::*;

    #[test]
    fn secret_roundtrip_and_tamper() {
        let b = SecretBox::from_hex(&"11".repeat(32)).unwrap();
        let sealed = b.encrypt("geheim").unwrap();
        assert_eq!(b.decrypt(&sealed).unwrap(), "geheim");
        let other = SecretBox::from_hex(&"22".repeat(32)).unwrap();
        assert!(other.decrypt(&sealed).is_err());
        assert!(b.decrypt("v1.x.y").is_err());
    }
}
