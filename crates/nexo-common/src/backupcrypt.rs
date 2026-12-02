//! Verschlüsselung von Backups im externen Speicher (Format „NXBK1“).
//!
//! Aufbau: 8 Byte Kopf, danach Blöcke aus je höchstens [`CHUNK`] Byte Klartext plus 16 Byte
//! Prüfwert (XChaCha20-Poly1305). Die Nonce besteht aus der Blocknummer und einem Merker für den
//! letzten Block. Weil jedes Backup einen eigenen Schlüssel hat, ist jede Nonce eindeutig.
//! Vertauschte, veränderte oder abgeschnittene Blöcke fallen beim Entschlüsseln auf.
//!
//! Jeder Block lässt sich einzeln berechnen. Darum kann der Node beliebige Ausschnitte
//! (Upload-Teile) erzeugen, ohne eine verschlüsselte Kopie auf die Platte zu schreiben, und ein
//! wiederholter Teil ist byte-gleich.

use anyhow::{anyhow, bail, Result};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};

pub const MAGIC: &[u8; 8] = b"NXBK1\0\0\0";
pub const CHUNK: usize = 1 << 20;
pub const TAG: usize = 16;
/// Länge eines vollen verschlüsselten Blocks.
pub const BLOCK: u64 = (CHUNK + TAG) as u64;

pub type Key = [u8; 32];

pub fn key_from_hex(s: &str) -> Result<Key> {
    let v = hex::decode(s.trim()).map_err(|_| anyhow!("ungültiger Backup-Schlüssel"))?;
    v.try_into().map_err(|_| anyhow!("ungültiger Backup-Schlüssel"))
}

/// Anzahl der Blöcke (mindestens einer, auch bei leerem Archiv).
pub fn chunks(plain_len: u64) -> u64 {
    plain_len.div_ceil(CHUNK as u64).max(1)
}

/// Größe der verschlüsselten Datei.
pub fn sealed_len(plain_len: u64) -> u64 {
    MAGIC.len() as u64 + plain_len + chunks(plain_len) * TAG as u64
}

fn nonce(idx: u64, last: bool) -> XNonce {
    let mut n = [0u8; 24];
    n[..8].copy_from_slice(&idx.to_le_bytes());
    n[8] = last as u8;
    n.into()
}

/// Verschlüsselt Block `idx`.
pub fn seal_chunk(key: &Key, idx: u64, last: bool, plain: &[u8]) -> Vec<u8> {
    XChaCha20Poly1305::new(key.into()).encrypt(&nonce(idx, last), Payload { msg: plain, aad: MAGIC }).expect("Verschlüsselung")
}

fn open_chunk(key: &Key, idx: u64, last: bool, sealed: &[u8]) -> Result<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .decrypt(&nonce(idx, last), Payload { msg: sealed, aad: MAGIC })
        .map_err(|_| anyhow!("Backup ist beschädigt oder der Schlüssel passt nicht (Block {})", idx + 1))
}

/// Entschlüsselt einen Datenstrom in beliebig großen Stücken.
pub struct Opener {
    key: Key,
    buf: Vec<u8>,
    idx: u64,
    header: bool,
}

impl Opener {
    pub fn new(key: Key) -> Self {
        Self { key, buf: Vec::new(), idx: 0, header: false }
    }

    /// Neue Daten; liefert den Klartext aller Blöcke, die sicher nicht der letzte sind.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        self.buf.extend_from_slice(data);
        if !self.header {
            if self.buf.len() < MAGIC.len() {
                return Ok(Vec::new());
            }
            if &self.buf[..MAGIC.len()] != MAGIC {
                bail!("Keine verschlüsselte Backup-Datei");
            }
            self.buf.drain(..MAGIC.len());
            self.header = true;
        }
        let mut out = Vec::new();
        // Ein Block ist erst dann sicher nicht der letzte, wenn danach noch Daten folgen.
        while self.buf.len() as u64 > BLOCK {
            let block: Vec<u8> = self.buf.drain(..BLOCK as usize).collect();
            out.extend(open_chunk(&self.key, self.idx, false, &block)?);
            self.idx += 1;
        }
        Ok(out)
    }

    /// Ende des Datenstroms: letzten Block prüfen (erkennt abgeschnittene Dateien).
    pub fn finish(mut self) -> Result<Vec<u8>> {
        if !self.header || self.buf.len() < TAG {
            bail!("Backup-Datei ist unvollständig");
        }
        let block = std::mem::take(&mut self.buf);
        open_chunk(&self.key, self.idx, true, &block)
    }
}

/// Verschlüsselt einen Datenstrom in beliebig großen Stücken (Gegenstück zu [`Opener`]).
pub struct Sealer {
    key: Key,
    buf: Vec<u8>,
    idx: u64,
    started: bool,
}

impl Sealer {
    pub fn new(key: Key) -> Self {
        Self { key, buf: Vec::new(), idx: 0, started: false }
    }

    fn head(&mut self) -> Vec<u8> {
        if self.started {
            Vec::new()
        } else {
            self.started = true;
            MAGIC.to_vec()
        }
    }

    /// Neue Klartext-Daten; liefert die fertigen Blöcke (der letzte wird erst bei `finish` geschrieben).
    pub fn push(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = self.head();
        self.buf.extend_from_slice(data);
        while self.buf.len() > CHUNK {
            let block: Vec<u8> = self.buf.drain(..CHUNK).collect();
            out.extend(seal_chunk(&self.key, self.idx, false, &block));
            self.idx += 1;
        }
        out
    }

    pub fn finish(mut self) -> Vec<u8> {
        let mut out = self.head();
        out.extend(seal_chunk(&self.key, self.idx, true, &self.buf));
        out
    }
}

/// Ganze Datei auf einmal verschlüsseln (für Tests und kleine Dateien).
pub fn seal_all(key: &Key, plain: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let n = chunks(plain.len() as u64);
    for i in 0..n {
        let s = (i as usize) * CHUNK;
        let e = (s + CHUNK).min(plain.len());
        out.extend(seal_chunk(key, i, i + 1 == n, &plain[s.min(plain.len())..e]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_all(key: &Key, data: &[u8], step: usize) -> Result<Vec<u8>> {
        let mut o = Opener::new(*key);
        let mut out = Vec::new();
        for c in data.chunks(step.max(1)) {
            out.extend(o.push(c)?);
        }
        out.extend(o.finish()?);
        Ok(out)
    }

    #[test]
    fn roundtrip_sizes() {
        let key = [7u8; 32];
        for len in [0usize, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 5] {
            let plain: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            let sealed = seal_all(&key, &plain);
            assert_eq!(sealed.len() as u64, sealed_len(len as u64), "Länge {len}");
            assert_eq!(open_all(&key, &sealed, 77_777).unwrap(), plain, "Länge {len}");
            assert_eq!(open_all(&key, &sealed, sealed.len()).unwrap(), plain);
        }
    }

    #[test]
    fn sealer_matches_seal_all() {
        let key = [3u8; 32];
        for len in [0usize, 5, CHUNK, CHUNK + 1, 3 * CHUNK] {
            let plain: Vec<u8> = (0..len).map(|i| (i % 241) as u8).collect();
            for step in [1000usize, CHUNK, 7 * CHUNK] {
                let mut s = Sealer::new(key);
                let mut out = Vec::new();
                for c in plain.chunks(step) {
                    out.extend(s.push(c));
                }
                out.extend(s.finish());
                assert!(out == seal_all(&key, &plain), "Länge {len}, Schritt {step}");
            }
        }
    }

    #[test]
    fn tamper_and_truncate() {
        let key = [1u8; 32];
        let plain = vec![42u8; 2 * CHUNK + 10];
        let sealed = seal_all(&key, &plain);
        assert!(open_all(&[2u8; 32], &sealed, 4096).is_err(), "falscher Schlüssel");
        let mut bad = sealed.clone();
        bad[100] ^= 1;
        assert!(open_all(&key, &bad, 4096).is_err(), "verändert");
        // Genau an einer Blockgrenze abgeschnitten: letzter Block fehlt.
        let cut = &sealed[..MAGIC.len() + 2 * BLOCK as usize];
        assert!(open_all(&key, cut, 4096).is_err(), "abgeschnitten");
        assert!(open_all(&key, &sealed[..sealed.len() - 1], 4096).is_err());
        assert!(open_all(&key, b"plain tar.gz data....", 4).is_err(), "unverschlüsselt");
    }
}
