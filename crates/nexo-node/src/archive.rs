//! Packen und Entpacken im Dateimanager (zip, tar, tar.gz, tar.zst).
//!
//! Alle Zugriffe laufen über `SafeRoot` (openat2 mit RESOLVE_BENEATH): Archiv-Einträge mit
//! `..`, Symlinks oder Gerätedateien können nichts außerhalb des Server-Verzeichnisses
//! anlegen oder lesen. Symlinks, Hardlinks und Spezialdateien werden grundsätzlich
//! übersprungen. Die geschriebene Datenmenge ist begrenzt (Speicherlimit des Servers bzw.
//! freier Platz der Node) – gezählt werden die tatsächlich geschriebenen Bytes, nicht die
//! Angaben im Archiv („Zip-Bombe“).

use crate::files::{clean_rel, OpenMode, SafeRoot};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

/// Obergrenze für Einträge pro Archiv (schützt vor Archiven mit Millionen leerer Dateien).
const MAX_ENTRIES: u64 = 500_000;

#[derive(Debug, Default, Serialize)]
pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    /// Übersprungene Einträge (Symlinks, Hardlinks, Gerätedateien, unsichere Pfade).
    pub skipped: u64,
    /// Bei `compress`: Pfad des neuen Archivs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Zip,
    Tar,
    TarGz,
    TarZst,
}

fn kind_of(name: &str) -> Result<Kind> {
    let n = name.to_ascii_lowercase();
    Ok(if n.ends_with(".zip") || n.ends_with(".jar") || n.ends_with(".mrpack") {
        Kind::Zip
    } else if n.ends_with(".tar.gz") || n.ends_with(".tgz") {
        Kind::TarGz
    } else if n.ends_with(".tar.zst") || n.ends_with(".tzst") {
        Kind::TarZst
    } else if n.ends_with(".tar") {
        Kind::Tar
    } else if n.ends_with(".rar") || n.ends_with(".7z") || n.ends_with(".tar.xz") || n.ends_with(".txz") || n.ends_with(".tar.bz2") {
        bail!("Dieses Archivformat wird nicht unterstützt – bitte als .zip oder .tar.gz packen")
    } else {
        bail!("Keine Archivdatei (unterstützt: .zip, .tar, .tar.gz, .tgz, .tar.zst)")
    })
}

/// Ob ein Dateiname ein unterstütztes Archiv ist (für die Oberfläche identisch implementiert).
#[cfg(test)]
fn is_archive(name: &str) -> bool {
    kind_of(name).is_ok()
}

/// Pfad eines Archiv-Eintrags → sicherer relativer Pfad. `..` wird abgelehnt (nicht nur
/// gekürzt), führende `/` und `./` werden entfernt.
fn entry_rel(name: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in name.components() {
        match c {
            Component::Normal(p) => {
                if p.as_encoded_bytes().contains(&0) {
                    return None;
                }
                out.push(p)
            }
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn path_str(p: &Path) -> Result<&str> {
    p.to_str().context("Dateiname ist kein gültiges UTF-8")
}

/// Zählt geschriebene Bytes und bricht ab, sobald das Budget überschritten würde.
struct Budget {
    left: u64,
    used: u64,
}

impl Budget {
    fn take(&mut self, n: u64) -> Result<()> {
        if n > self.left {
            bail!("Nicht genug Speicherplatz – das Archiv ist entpackt größer als der freie Platz des Servers");
        }
        self.left -= n;
        self.used += n;
        Ok(())
    }
}

/// Kopiert höchstens bis zum Budget; gezählt wird, was wirklich ankommt.
fn copy_limited(src: &mut impl Read, dst: &mut impl Write, budget: &mut Budget) -> Result<u64> {
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("Archiv lesen"),
        };
        budget.take(n as u64)?;
        dst.write_all(&buf[..n]).context("Datei schreiben")?;
        total += n as u64;
    }
    Ok(total)
}

const WRITE_NEW: OpenMode = OpenMode { read: false, write: true, create: true, truncate: true, append: false, exclusive: false };
const READ: OpenMode = OpenMode { read: true, write: false, create: false, truncate: false, append: false, exclusive: false };

impl SafeRoot {
    /// Entpackt `archive` in den Ordner `dest`. Vorhandene Dateien werden überschrieben.
    pub fn extract(&self, archive: &str, dest: &str, max_bytes: u64) -> Result<Stats> {
        let kind = kind_of(archive)?;
        let dest = clean_rel(dest)?;
        if !dest.as_os_str().is_empty() {
            self.mkdir_all(&dest)?;
        }
        let file = self.open_file(archive, READ)?;
        let mut budget = Budget { left: max_bytes, used: 0 };
        let mut stats = Stats::default();
        match kind {
            Kind::Zip => self.extract_zip(file, &dest, &mut budget, &mut stats)?,
            Kind::Tar => self.extract_tar(file, &dest, &mut budget, &mut stats)?,
            Kind::TarGz => self.extract_tar(flate2::read::MultiGzDecoder::new(file), &dest, &mut budget, &mut stats)?,
            Kind::TarZst => self.extract_tar(zstd::stream::read::Decoder::new(file)?, &dest, &mut budget, &mut stats)?,
        }
        stats.bytes = budget.used;
        Ok(stats)
    }

    /// Legt eine Datei aus dem Archiv an (nur reguläre Dateien, Rechte ohne setuid/setgid).
    fn put_file(&self, rel: &Path, src: &mut impl Read, mode: Option<u32>, budget: &mut Budget) -> Result<()> {
        if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.mkdir_all(parent)?;
        }
        let mut out = self.open_file(path_str(rel)?, WRITE_NEW)?;
        copy_limited(src, &mut out, budget)?;
        if let Some(m) = mode.map(|m| m & 0o777).filter(|m| *m != 0) {
            // Nie ohne Leserecht für den Besitzer anlegen, sonst kommt der Gameserver nicht heran.
            let _ = out.set_permissions(std::fs::Permissions::from_mode(m | 0o600));
        }
        Ok(())
    }

    fn extract_zip(&self, file: std::fs::File, dest: &Path, budget: &mut Budget, stats: &mut Stats) -> Result<()> {
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).context("Zip-Archiv ist beschädigt oder unvollständig")?;
        if zip.len() as u64 > MAX_ENTRIES {
            bail!("Archiv enthält zu viele Einträge ({})", zip.len());
        }
        for i in 0..zip.len() {
            let mut entry = match zip.by_index(i) {
                Ok(e) => e,
                Err(zip::result::ZipError::UnsupportedArchive(m)) => bail!("Zip-Eintrag wird nicht unterstützt: {m}"),
                Err(e) => return Err(e).context("Zip-Eintrag lesen"),
            };
            if entry.encrypted() {
                bail!("Passwortgeschützte Zip-Archive werden nicht unterstützt");
            }
            let mode = entry.unix_mode();
            // Symlinks und andere Spezialeinträge (Unix-Typbits) überspringen.
            if mode.is_some_and(|m| m & 0o170000 != 0 && m & 0o170000 != 0o100000 && m & 0o170000 != 0o040000) {
                stats.skipped += 1;
                continue;
            }
            let Some(rel) = entry.enclosed_name().as_deref().and_then(entry_rel) else {
                stats.skipped += 1;
                continue;
            };
            let target = dest.join(&rel);
            if entry.is_dir() {
                self.mkdir_all(&target)?;
                stats.dirs += 1;
            } else {
                self.put_file(&target, &mut entry, mode, budget)
                    .with_context(|| format!("{} entpacken", rel.display()))?;
                stats.files += 1;
            }
        }
        Ok(())
    }

    fn extract_tar(&self, reader: impl Read, dest: &Path, budget: &mut Budget, stats: &mut Stats) -> Result<()> {
        use tar::EntryType;
        let mut ar = tar::Archive::new(reader);
        let mut count = 0u64;
        for entry in ar.entries().context("Tar-Archiv ist beschädigt")? {
            let mut entry = entry.context("Tar-Archiv ist beschädigt oder unvollständig")?;
            count += 1;
            if count > MAX_ENTRIES {
                bail!("Archiv enthält zu viele Einträge");
            }
            let kind = entry.header().entry_type();
            let Some(rel) = entry.path().ok().as_deref().and_then(entry_rel) else {
                stats.skipped += 1;
                continue;
            };
            let target = dest.join(&rel);
            match kind {
                EntryType::Directory => {
                    self.mkdir_all(&target)?;
                    stats.dirs += 1;
                }
                EntryType::Regular | EntryType::Continuous => {
                    let mode = entry.header().mode().ok();
                    self.put_file(&target, &mut entry, mode, budget)
                        .with_context(|| format!("{} entpacken", rel.display()))?;
                    stats.files += 1;
                }
                // Symlinks, Hardlinks, Geräte, FIFOs: nie anlegen.
                _ => stats.skipped += 1,
            }
        }
        Ok(())
    }

    /// Packt die Einträge `names` aus dem Ordner `dir` in ein neues Zip-Archiv im selben Ordner.
    pub fn compress(&self, dir: &str, names: &[String], max_bytes: u64) -> Result<Stats> {
        if names.is_empty() {
            bail!("Nichts ausgewählt");
        }
        let dir = clean_rel(dir)?;
        let mut items = Vec::new();
        for n in names {
            // Nur direkte Einträge des Ordners (kein Pfad, kein `..`).
            if n.is_empty() || n.contains('/') || n == "." || n == ".." {
                bail!("Ungültiger Name: {n}");
            }
            items.push(n.as_str());
        }
        let base = if items.len() == 1 {
            items[0].trim_end_matches(".zip").to_string()
        } else {
            format!("archiv-{}", chrono::Local::now().format("%Y-%m-%d-%H%M%S"))
        };
        // Freien Namen suchen: name.zip, name-2.zip, …
        let mut name = format!("{base}.zip");
        let mut out = None;
        for i in 2..1000 {
            let rel = dir.join(&name);
            match self.open_file(path_str(&rel)?, OpenMode { exclusive: true, ..WRITE_NEW }) {
                Ok(f) => {
                    out = Some((rel, f));
                    break;
                }
                Err(e) if e.to_string().contains("existiert") || e.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::AlreadyExists) => {
                    name = format!("{base}-{i}.zip");
                }
                Err(e) => return Err(e),
            }
        }
        let (out_rel, out_file) = out.context("Kein freier Archivname")?;
        let mut stats = Stats { archive: Some(format!("/{}", path_str(&out_rel)?)), ..Default::default() };
        let result = (|| -> Result<u64> {
            let mut zip = zip::ZipWriter::new(Limited { inner: out_file, budget: Budget { left: max_bytes, used: 0 } });
            let mut entries = 0u64;
            for item in &items {
                self.zip_add(&mut zip, &dir, Path::new(item), &mut stats, &mut entries)?;
            }
            let w = zip.finish().context("Archiv abschließen")?;
            Ok(w.budget.used)
        })();
        match result {
            Ok(bytes) => {
                stats.bytes = bytes;
                Ok(stats)
            }
            Err(e) => {
                // Halbfertiges Archiv nicht liegen lassen.
                let _ = self.remove_file(path_str(&out_rel)?);
                Err(e)
            }
        }
    }

    fn zip_add(&self, zip: &mut zip::ZipWriter<Limited>, dir: &Path, rel: &Path, stats: &mut Stats, entries: &mut u64) -> Result<()> {
        *entries += 1;
        if *entries > MAX_ENTRIES {
            bail!("Zu viele Dateien für ein Archiv");
        }
        let full = dir.join(rel);
        let full_s = path_str(&full)?;
        let meta = self.stat(full_s, false)?;
        let name = path_str(rel)?;
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(meta.mode() & 0o777)
            .last_modified_time(zip_time(meta.mtime()));
        if meta.file_type().is_symlink() {
            stats.skipped += 1;
        } else if meta.is_dir() {
            zip.add_directory(format!("{name}/"), opts)?;
            stats.dirs += 1;
            let mut children = self.list_meta(full_s)?;
            children.sort_by(|a, b| a.0.cmp(&b.0));
            for (child, _) in children {
                self.zip_add(zip, dir, &rel.join(child), stats, entries)?;
            }
        } else if meta.is_file() {
            let mut f = self.open_file(full_s, READ)?;
            zip.start_file(name, opts.large_file(meta.len() >= u32::MAX as u64))?;
            std::io::copy(&mut f, zip).with_context(|| format!("{name} packen"))?;
            stats.files += 1;
        } else {
            stats.skipped += 1; // FIFOs, Sockets, Geräte
        }
        Ok(())
    }
}

/// Zeitstempel für Zip (DOS-Format, 1980–2107); außerhalb davon der Standardwert.
fn zip_time(mtime: i64) -> zip::DateTime {
    use chrono::{Datelike, Timelike};
    chrono::DateTime::from_timestamp(mtime, 0)
        .map(|t| t.with_timezone(&chrono::Local))
        .and_then(|t| zip::DateTime::from_date_and_time(t.year().try_into().ok()?, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8).ok())
        .unwrap_or_default()
}

/// Archivdatei mit Größenbudget (Zip braucht Write + Seek).
struct Limited {
    inner: std::fs::File,
    budget: Budget,
}

impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.budget.take(buf.len() as u64).map_err(|e| std::io::Error::other(e.to_string()))?;
        self.inner.write_all(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl Seek for Limited {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (tempfile::TempDir, SafeRoot) {
        let dir = tempfile::tempdir().unwrap();
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let r = SafeRoot::new(dir.path().to_path_buf(), uid, gid);
        (dir, r)
    }

    fn tar_with(entries: &[(&str, tar::EntryType, &[u8], Option<&str>)]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (path, kind, data, link) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(*kind);
            h.set_size(data.len() as u64);
            h.set_mode(0o4755);
            // Pfad roh setzen, damit auch „../“ im Test landet (set_path würde es ablehnen).
            let raw = &mut h.as_old_mut().name;
            raw[..path.len()].copy_from_slice(path.as_bytes());
            if let Some(l) = link {
                h.set_link_name(l).unwrap();
            }
            h.set_cksum();
            b.append(&h, *data).unwrap();
        }
        b.into_inner().unwrap()
    }

    #[test]
    fn formats() {
        assert!(is_archive("Welt.ZIP") && is_archive("a.tar.gz") && is_archive("a.tgz") && is_archive("a.tar.zst") && is_archive("a.tar"));
        assert!(!is_archive("a.txt") && !is_archive("a.rar") && !is_archive("a.gz"));
        assert_eq!(entry_rel(Path::new("/./a/b")), Some(PathBuf::from("a/b")));
        assert_eq!(entry_rel(Path::new("a/../../b")), None);
        assert_eq!(entry_rel(Path::new("./")), None);
    }

    #[test]
    fn tar_stays_inside_and_skips_links() {
        let (d, r) = root();
        let outside = tempfile::tempdir().unwrap();
        // Symlink im Server-Ordner, der nach außen zeigt (z. B. vom Gameserver angelegt).
        std::os::unix::fs::symlink(outside.path(), d.path().join("raus")).unwrap();
        let data = tar_with(&[
            ("ok/datei.txt", tar::EntryType::Regular, b"hallo", None),
            ("../boese.txt", tar::EntryType::Regular, b"x", None),
            ("raus/pwned.txt", tar::EntryType::Regular, b"x", None),
            ("link", tar::EntryType::Symlink, b"", Some("/etc/passwd")),
            ("hard", tar::EntryType::Link, b"", Some("/etc/passwd")),
            ("dev", tar::EntryType::Char, b"", None),
        ]);
        r.write("a.tar", &data).unwrap();
        let err = r.extract("a.tar", "", 1 << 20);
        // „raus/…“ geht über einen Symlink nach außen → Fehler, nichts landet außen.
        assert!(err.is_err());
        assert!(!outside.path().join("pwned.txt").exists());
        assert!(!d.path().parent().unwrap().join("boese.txt").exists());
        assert_eq!(std::fs::read(d.path().join("ok/datei.txt")).unwrap(), b"hallo");
        // setuid wurde entfernt
        let m = std::fs::metadata(d.path().join("ok/datei.txt")).unwrap().permissions().mode();
        assert_eq!(m & 0o7777, 0o755);

        // Ohne den Symlink-Eintrag: läuft durch, Links/Geräte übersprungen.
        let data = tar_with(&[
            ("ok/b.txt", tar::EntryType::Regular, b"b", None),
            ("../boese.txt", tar::EntryType::Regular, b"x", None),
            ("link", tar::EntryType::Symlink, b"", Some("/etc/passwd")),
            ("hard", tar::EntryType::Link, b"", Some("/etc/passwd")),
            ("dev", tar::EntryType::Char, b"", None),
        ]);
        r.write("b.tar", &data).unwrap();
        let s = r.extract("b.tar", "ziel", 1 << 20).unwrap();
        assert_eq!((s.files, s.skipped), (1, 4));
        assert!(d.path().join("ziel/ok/b.txt").exists());
        assert!(!d.path().join("ziel/link").exists() && !d.path().join("ziel/hard").exists());
    }

    #[test]
    fn budget_counts_real_bytes() {
        let (_d, r) = root();
        let mut b = tar::Builder::new(Vec::new());
        let big = vec![0u8; 100_000];
        let mut h = tar::Header::new_gnu();
        h.set_size(big.len() as u64);
        h.set_mode(0o644);
        b.append_data(&mut h, "gross.bin", &big[..]).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&b.into_inner().unwrap()).unwrap();
        r.write("x.tar.gz", &gz.finish().unwrap()).unwrap();
        assert!(r.extract("x.tar.gz", "", 50_000).unwrap_err().to_string().contains("gross.bin"));
        assert_eq!(r.extract("x.tar.gz", "", 200_000).unwrap().bytes, 100_000);
    }

    #[test]
    fn zip_roundtrip_skips_symlinks() {
        let (d, r) = root();
        r.write("welt/level.dat", b"level").unwrap();
        r.write("welt/region/r.0.0.mca", &vec![7u8; 5000]).unwrap();
        r.write("server.properties", b"motd=hi").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.path().join("welt/passwd")).unwrap();
        let s = r.compress("", &["welt".into(), "server.properties".into()], 1 << 20).unwrap();
        let archive = s.archive.clone().unwrap();
        assert!(archive.starts_with("/archiv-") && archive.ends_with(".zip"));
        assert_eq!((s.files, s.skipped), (3, 1));
        // Einzelner Ordner → name.zip, zweites Mal name-2.zip
        assert_eq!(r.compress("", &["welt".into()], 1 << 20).unwrap().archive.unwrap(), "/welt.zip");
        assert_eq!(r.compress("", &["welt".into()], 1 << 20).unwrap().archive.unwrap(), "/welt-2.zip");
        assert!(r.compress("", &["../etc".into()], 1 << 20).is_err());

        let e = r.extract(&archive, "kopie", 1 << 20).unwrap();
        assert_eq!(e.files, 3);
        assert_eq!(std::fs::read(d.path().join("kopie/welt/level.dat")).unwrap(), b"level");
        assert_eq!(std::fs::read(d.path().join("kopie/welt/region/r.0.0.mca")).unwrap().len(), 5000);
        assert!(!d.path().join("kopie/welt/passwd").exists());

        // Budget beim Packen: halbfertiges Archiv wird entfernt.
        let n = std::fs::read_dir(d.path()).unwrap().count();
        assert!(r.compress("", &["welt".into()], 100).is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), n);
    }

    #[test]
    fn zip_rejects_traversal_names() {
        let (d, r) = root();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        w.start_file("../../boese.txt", o).unwrap();
        w.write_all(b"x").unwrap();
        w.start_file("/abs/ok.txt", o).unwrap();
        w.write_all(b"y").unwrap();
        w.start_file("gut.txt", o).unwrap();
        w.write_all(b"z").unwrap();
        r.write("t.zip", &w.finish().unwrap().into_inner()).unwrap();
        let s = r.extract("t.zip", "", 1 << 20).unwrap();
        assert!(d.path().join("gut.txt").exists());
        assert!(!d.path().parent().unwrap().join("boese.txt").exists());
        assert!(s.skipped >= 1);
    }
}
