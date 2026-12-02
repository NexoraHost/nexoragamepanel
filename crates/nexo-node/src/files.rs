//! Sicherer Dateizugriff innerhalb eines Server-Verzeichnisses.
//!
//! Gameserver können im eigenen Verzeichnis beliebige Symlinks anlegen. Da der Daemon
//! als root läuft, wird jeder Pfad mit `openat2(RESOLVE_BENEATH)` aufgelöst: der Kernel
//! garantiert, dass kein Zugriff (auch nicht über Symlinks oder `..`) das
//! Server-Verzeichnis verlässt – ohne Race-Conditions zwischen Prüfung und Zugriff.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path, PathBuf},
};

const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_BENEATH: u64 = 0x08;

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

#[derive(Debug, Clone)]
pub struct SafeRoot {
    root: PathBuf,
    uid: u32,
    gid: u32,
}

#[derive(Debug, Serialize)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: i64,
    pub mode: u32,
}

/// Bereinigt einen vom Nutzer gelieferten Pfad zu einem relativen Pfad ohne `..`.
pub fn clean_rel(path: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in Path::new(path).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    bail!("Pfad verlässt das Server-Verzeichnis");
                }
            }
            Component::Prefix(_) => bail!("ungültiger Pfad"),
        }
    }
    Ok(out)
}

fn cstr(p: &Path) -> Result<CString> {
    Ok(CString::new(p.as_os_str().as_bytes())?)
}

fn last_err<T>(what: &str) -> Result<T> {
    Err(std::io::Error::last_os_error()).context(what.to_string())
}

impl SafeRoot {
    pub fn new(root: PathBuf, uid: u32, gid: u32) -> Self {
        Self { root, uid, gid }
    }

    fn root_fd(&self) -> Result<OwnedFd> {
        let p = cstr(&self.root)?;
        let fd = unsafe {
            libc::open(
                p.as_ptr(),
                libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return last_err("Server-Verzeichnis öffnen");
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Öffnet `rel` relativ zum Server-Verzeichnis, ohne es verlassen zu können.
    fn open_beneath(&self, rel: &Path, flags: i32, mode: u32) -> Result<OwnedFd> {
        let root = self.root_fd()?;
        let target = if rel.as_os_str().is_empty() {
            cstr(Path::new("."))?
        } else {
            cstr(rel)?
        };
        let how = OpenHow {
            flags: (flags | libc::O_CLOEXEC) as u64,
            // openat2 lehnt einen Modus ohne O_CREAT mit EINVAL ab.
            mode: if flags & libc::O_CREAT != 0 {
                mode as u64
            } else {
                0
            },
            resolve: RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS,
        };
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                root.as_raw_fd(),
                target.as_ptr(),
                &how as *const OpenHow,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd < 0 {
            return last_err(&format!("{} öffnen", rel.display()));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
    }

    /// Öffnet ein Verzeichnis innerhalb der Wurzel (Symlinks nur, wenn sie innen bleiben).
    pub fn open_dir(&self, rel: &Path) -> Result<OwnedFd> {
        self.open_beneath(rel, libc::O_DIRECTORY | libc::O_RDONLY, 0)
    }

    /// Öffnet das Elternverzeichnis von `rel` und liefert (dirfd, Dateiname).
    fn open_parent(&self, rel: &Path) -> Result<(OwnedFd, CString)> {
        let name = rel.file_name().context("Pfad ohne Dateinamen")?;
        let parent = rel.parent().unwrap_or(Path::new(""));
        let dir = self.open_beneath(parent, libc::O_DIRECTORY | libc::O_RDONLY, 0)?;
        Ok((dir, CString::new(name.as_bytes())?))
    }

    pub fn list(&self, path: &str) -> Result<Vec<DirEntry>> {
        let rel = clean_rel(path)?;
        let dir = self.open_beneath(&rel, libc::O_DIRECTORY | libc::O_RDONLY, 0)?;
        let mut out = Vec::new();
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let entry = entry?;
            let meta = entry.metadata()?; // lstat – folgt keinen Symlinks
            out.push(DirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_dir: meta.is_dir(),
                is_symlink: meta.file_type().is_symlink(),
                size: meta.len(),
                modified: meta.mtime(),
                mode: meta.mode() & 0o7777,
            });
        }
        // Kleinschreibung nur einmal pro Eintrag berechnen (große Ordner mit tausenden Dateien).
        out.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(out)
    }

    /// Öffnet NUR reguläre Dateien. Erst ohne Zugriff (`O_PATH`) öffnen und den Typ prüfen,
    /// dann genau dieses Inode öffnen – FIFOs (würden blockieren) und Gerätedateien (z. B. ein
    /// vom Kunden angelegter Watchdog) werden so nie wirklich geöffnet.
    fn open_regular(&self, rel: &Path, flags: i32, mode: u32) -> Result<File> {
        match self.open_beneath(rel, libc::O_PATH | libc::O_NOFOLLOW, 0) {
            Ok(pfd) => {
                if flags & libc::O_CREAT != 0 && flags & libc::O_EXCL != 0 {
                    bail!("Datei existiert bereits");
                }
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe { libc::fstat(pfd.as_raw_fd(), &mut st) } != 0 {
                    return last_err("Dateityp prüfen");
                }
                if st.st_mode & libc::S_IFMT != libc::S_IFREG {
                    bail!("keine reguläre Datei");
                }
                let p = CString::new(format!("/proc/self/fd/{}", pfd.as_raw_fd()))?;
                let fd = unsafe {
                    libc::open(
                        p.as_ptr(),
                        (flags & !(libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW))
                            | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return last_err("Datei öffnen");
                }
                Ok(unsafe { File::from_raw_fd(fd) })
            }
            Err(e)
                if flags & libc::O_CREAT != 0
                    && e.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                // Neu anlegen – O_EXCL: taucht zwischendurch etwas anderes auf, schlägt es fehl.
                Ok(File::from(self.open_beneath(
                    rel,
                    flags | libc::O_EXCL | libc::O_NOFOLLOW,
                    mode,
                )?))
            }
            Err(e) => Err(e),
        }
    }

    pub fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>> {
        let rel = clean_rel(path)?;
        let mut file = self.open_regular(&rel, libc::O_RDONLY, 0)?;
        let mut buf = Vec::new();
        Read::by_ref(&mut file)
            .take(max_bytes + 1)
            .read_to_end(&mut buf)?;
        if buf.len() as u64 > max_bytes {
            bail!("Datei ist größer als {max_bytes} Bytes");
        }
        Ok(buf)
    }

    /// Liest eine Datei, falls vorhanden (für Config-Dateien).
    pub fn read_optional(&self, path: &str, max_bytes: u64) -> Result<Option<Vec<u8>>> {
        match self.read(path, max_bytes) {
            Ok(b) => Ok(Some(b)),
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Schreibt atomar (temporäre Datei + rename) und setzt den Besitzer auf den Server-Nutzer.
    pub fn write(&self, path: &str, data: &[u8]) -> Result<()> {
        let rel = clean_rel(path)?;
        if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.mkdir_all(parent)?;
        }
        let (dir, name) = self.open_parent(&rel)?;
        let tmp = CString::new(format!(".nexo-tmp-{}", uuid::Uuid::new_v4().simple()))?;
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                tmp.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o644,
            )
        };
        if fd < 0 {
            return last_err("temporäre Datei anlegen");
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let result = (|| -> Result<()> {
            file.write_all(data)?;
            file.sync_data()?;
            if unsafe { libc::fchown(file.as_raw_fd(), self.uid, self.gid) } != 0 {
                return last_err("Besitzer setzen");
            }
            if unsafe {
                libc::renameat(
                    dir.as_raw_fd(),
                    tmp.as_ptr(),
                    dir.as_raw_fd(),
                    name.as_ptr(),
                )
            } != 0
            {
                return last_err("Datei ersetzen");
            }
            Ok(())
        })();
        if result.is_err() {
            unsafe { libc::unlinkat(dir.as_raw_fd(), tmp.as_ptr(), 0) };
        }
        result
    }

    pub fn mkdir_all(&self, rel: &Path) -> Result<()> {
        let mut current = PathBuf::new();
        for part in rel.components() {
            let Component::Normal(part) = part else {
                bail!("ungültiger Pfad")
            };
            let dir = self.open_beneath(&current, libc::O_DIRECTORY | libc::O_RDONLY, 0)?;
            let name = CString::new(part.as_bytes())?;
            if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o755) } == 0 {
                unsafe {
                    libc::fchownat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        self.uid,
                        self.gid,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                };
            } else if std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists {
                return last_err("Ordner anlegen");
            }
            current.push(part);
        }
        Ok(())
    }

    pub fn mkdir(&self, path: &str) -> Result<()> {
        self.mkdir_all(&clean_rel(path)?)
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        let rel = clean_rel(path)?;
        let (dir, name) = self.open_parent(&rel)?;
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EISDIR) {
            return Err(err).context("löschen");
        }
        // Verzeichnis: std::fs::remove_dir_all folgt keinen Symlinks.
        let p = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
            .join(rel.file_name().unwrap());
        std::fs::remove_dir_all(p).context("Ordner löschen")
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (from_rel, to_rel) = (clean_rel(from)?, clean_rel(to)?);
        let (from_dir, from_name) = self.open_parent(&from_rel)?;
        let (to_dir, to_name) = self.open_parent(&to_rel)?;
        if unsafe {
            libc::renameat(
                from_dir.as_raw_fd(),
                from_name.as_ptr(),
                to_dir.as_raw_fd(),
                to_name.as_ptr(),
            )
        } != 0
        {
            return last_err("umbenennen");
        }
        Ok(())
    }
}

// ---------------- Erweiterungen für SFTP ----------------

/// Gewünschter Öffnungsmodus (aus den SFTP-Flags abgeleitet).
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenMode {
    pub read: bool,
    pub write: bool,
    pub create: bool,
    pub truncate: bool,
    pub append: bool,
    pub exclusive: bool,
}

impl SafeRoot {
    /// Öffnet eine reguläre Datei innerhalb des Server-Verzeichnisses (nie Symlinks, FIFOs, Geräte).
    pub fn open_file(&self, path: &str, m: OpenMode) -> Result<File> {
        let rel = clean_rel(path)?;
        if rel.as_os_str().is_empty() {
            bail!("ist ein Verzeichnis");
        }
        let mut flags = match (m.read, m.write) {
            (_, false) => libc::O_RDONLY,
            (false, true) => libc::O_WRONLY,
            (true, true) => libc::O_RDWR,
        };
        if m.write && m.create {
            flags |= libc::O_CREAT;
        }
        if m.write && m.truncate {
            flags |= libc::O_TRUNC;
        }
        if m.write && m.append {
            flags |= libc::O_APPEND;
        }
        if m.create && m.exclusive {
            flags |= libc::O_EXCL;
        }
        let file = self.open_regular(&rel, flags, 0o644)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            bail!("keine reguläre Datei");
        }
        // Vom Daemon (root) neu angelegte Dateien gehören dem Server-Benutzer.
        if meta.uid() == 0 && unsafe { libc::fchown(file.as_raw_fd(), self.uid, self.gid) } != 0 {
            return last_err("Besitzer setzen");
        }
        Ok(file)
    }

    /// stat (follow = true) bzw. lstat (follow = false) – Symlinks werden nur innerhalb aufgelöst.
    pub fn stat(&self, path: &str, follow: bool) -> Result<std::fs::Metadata> {
        let rel = clean_rel(path)?;
        let flags = libc::O_PATH | if follow { 0 } else { libc::O_NOFOLLOW };
        Ok(File::from(self.open_beneath(&rel, flags, 0)?).metadata()?)
    }

    /// Verzeichnisinhalt mit vollständigen Metadaten (lstat).
    pub fn list_meta(&self, path: &str) -> Result<Vec<(String, std::fs::Metadata)>> {
        let rel = clean_rel(path)?;
        let dir = self.open_beneath(&rel, libc::O_DIRECTORY | libc::O_RDONLY, 0)?;
        let mut out = Vec::new();
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let entry = entry?;
            out.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata()?,
            ));
        }
        Ok(out)
    }

    /// Löscht nur Dateien/Symlinks (SFTP `remove`).
    pub fn remove_file(&self, path: &str) -> Result<()> {
        let rel = clean_rel(path)?;
        let (dir, name) = self.open_parent(&rel)?;
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return last_err("löschen");
        }
        Ok(())
    }

    /// Löscht ein leeres Verzeichnis (SFTP `rmdir`).
    pub fn rmdir(&self, path: &str) -> Result<()> {
        let rel = clean_rel(path)?;
        if rel.as_os_str().is_empty() {
            bail!("Wurzelverzeichnis kann nicht gelöscht werden");
        }
        let (dir, name) = self.open_parent(&rel)?;
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            return last_err("Ordner löschen");
        }
        Ok(())
    }

    /// Setzt Rechte (ohne setuid/setgid/sticky), Größe und Zeitstempel. Besitzer bleibt fest.
    pub fn set_attrs(
        &self,
        path: &str,
        mode: Option<u32>,
        size: Option<u64>,
        mtime: Option<u32>,
        atime: Option<u32>,
    ) -> Result<()> {
        let rel = clean_rel(path)?;
        let meta = self.stat(path, false)?;
        if meta.file_type().is_symlink() {
            bail!("Attribute von Symlinks können nicht geändert werden");
        }
        let flags = if meta.is_dir() {
            libc::O_DIRECTORY | libc::O_RDONLY
        } else {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK
        };
        let file = File::from(self.open_beneath(&rel, flags, 0)?);
        if let Some(mode) = mode {
            if unsafe { libc::fchmod(file.as_raw_fd(), mode & 0o777) } != 0 {
                return last_err("Rechte setzen");
            }
        }
        if let Some(size) = size {
            if !meta.is_file() {
                bail!("Größe nur bei Dateien änderbar");
            }
            self.open_file(
                path,
                OpenMode {
                    write: true,
                    ..Default::default()
                },
            )?
            .set_len(size)?;
        }
        if mtime.is_some() || atime.is_some() {
            let to_time = |t: u32| std::time::UNIX_EPOCH + std::time::Duration::from_secs(t as u64);
            let mut times = std::fs::FileTimes::new();
            if let Some(m) = mtime {
                times = times.set_modified(to_time(m));
            }
            if let Some(a) = atime {
                times = times.set_accessed(to_time(a));
            }
            file.set_times(times)?;
        }
        Ok(())
    }
}

/// Normalisierter Anzeigepfad innerhalb des Servers (immer absolut). `..` oberhalb der
/// Wurzel bleibt bei `/` stehen (wie bei chroot) – reine Anzeige, Zugriffe prüft `SafeRoot`.
pub fn display_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (tempfile::TempDir, SafeRoot) {
        let dir = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::getuid() };
        let gid = unsafe { libc::getgid() };
        let r = SafeRoot::new(dir.path().to_path_buf(), uid, gid);
        (dir, r)
    }

    #[test]
    fn write_read_list_delete() {
        let (_d, r) = root();
        r.write("plugins/config.yml", b"a: 1").unwrap();
        assert_eq!(r.read("plugins/config.yml", 100).unwrap(), b"a: 1");
        assert_eq!(r.list("").unwrap()[0].name, "plugins");
        r.rename("plugins/config.yml", "plugins/c.yml").unwrap();
        r.delete("plugins").unwrap();
        assert!(r.list("").unwrap().is_empty());
    }

    #[test]
    fn blocks_symlink_escape() {
        let (d, r) = root();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "geheim").unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("escape")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.path().join("passwd")).unwrap();

        assert!(r.read("escape/secret", 100).is_err());
        assert!(r.read("passwd", 10_000).is_err());
        assert!(r.write("escape/pwned", b"x").is_err());
        assert!(r.list("escape").is_err());
        assert!(!outside.path().join("pwned").exists());

        // Überschreiben eines Symlinks ersetzt den Link, nicht das Ziel.
        r.write("passwd", b"harmlos").unwrap();
        assert!(std::fs::read_to_string("/etc/passwd").unwrap() != "harmlos");
        // Löschen eines Symlinks auf einen Ordner löscht nur den Link.
        r.delete("escape").unwrap();
        assert!(outside.path().join("secret").exists());
    }

    #[test]
    fn rejects_parent_traversal() {
        let (_d, r) = root();
        assert!(clean_rel("../../etc/passwd").is_err());
        assert_eq!(clean_rel("/a/./b/../c").unwrap(), PathBuf::from("a/c"));
        assert!(r.read("../x", 10).is_err());
    }

    #[test]
    fn sftp_ops_stay_inside() {
        let (d, r) = root();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        let w = OpenMode {
            write: true,
            create: true,
            truncate: true,
            ..Default::default()
        };
        assert!(
            r.open_file("link/x", w).is_err(),
            "Schreiben über Symlink nach außen"
        );
        assert!(r.open_file("../x", w).is_err());
        assert!(
            r.stat("link/", true).is_err(),
            "stat über Symlink nach außen"
        );
        assert!(r.set_attrs("link", Some(0o777), None, None, None).is_err());

        // FIFO darf nicht geöffnet werden (würde sonst blockieren / Spezialdatei)
        let fifo = std::ffi::CString::new(d.path().join("fifo").as_os_str().as_bytes()).unwrap();
        unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) };
        assert!(r
            .open_file(
                "fifo",
                OpenMode {
                    read: true,
                    ..Default::default()
                }
            )
            .is_err());

        // normale Nutzung + setuid-Bit wird entfernt
        use std::io::Write as _;
        r.open_file("plugins/a.txt", w).map(|_| ()).unwrap_err(); // Ordner fehlt
        r.mkdir("plugins").unwrap();
        r.open_file("plugins/a.txt", w)
            .unwrap()
            .write_all(b"hallo")
            .unwrap();
        r.set_attrs(
            "plugins/a.txt",
            Some(0o4777),
            Some(2),
            Some(1_700_000_000),
            None,
        )
        .unwrap();
        let m = r.stat("plugins/a.txt", true).unwrap();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777,
            0o777
        );
        assert_eq!(m.len(), 2);
        assert!(r.rmdir("plugins").is_err()); // nicht leer
        r.remove_file("plugins/a.txt").unwrap();
        r.rmdir("plugins").unwrap();
        assert!(r.rmdir("").is_err());
        assert_eq!(display_path("/a/../b/./c"), "/b/c");
        assert_eq!(display_path(""), "/");
        assert_eq!(display_path("../../etc"), "/etc"); // bleibt innerhalb der Wurzel
    }
}
