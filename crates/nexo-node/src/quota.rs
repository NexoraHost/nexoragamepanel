//! Plattenplatz pro Gameserver.
//!
//! Zwei Stufen:
//! 1. **Kernel-Quota** (hart): Kann das Dateisystem Projekt-Quotas (XFS mit `prjquota`, ext4 mit
//!    Feature `project` + Mount-Option `prjquota`), bekommt jedes Server-Verzeichnis eine eigene
//!    Projekt-ID (= Server-UID) mit Blockgrenze. Schreiben über das Limit schlägt sofort mit
//!    „Kein Speicherplatz“ fehl – auch aus dem Gameserver heraus. Belegung kommt ohne Scan direkt
//!    vom Kernel.
//! 2. **Messung** (überall): Belegung wird regelmäßig gezählt (ohne Symlinks zu folgen, Hardlinks
//!    einmal). Der Daemon setzt das Limit durch: Schreiben über Dateimanager/SFTP gesperrt, Server
//!    gestoppt, Start verweigert – bis wieder Platz frei ist.

use anyhow::{bail, Result};
use std::{
    collections::HashSet,
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
};

const PRJQUOTA: i32 = 2;
const Q_GETINFO: i32 = 0x800005;
const Q_GETQUOTA: i32 = 0x800007;
const Q_SETQUOTA: i32 = 0x800008;
const QIF_BLIMITS: u32 = 1;
const QIF_ILIMITS: u32 = 4;
/// quotactl_fd (seit Linux 5.14) – braucht kein Blockgerät, nur ein Verzeichnis auf dem Dateisystem.
const SYS_QUOTACTL_FD: libc::c_long = 443;
// Als Bitmuster; `libc::Ioctl` ist je nach libc (glibc/musl) c_ulong oder c_int.
const FS_IOC_FSGETXATTR: u32 = 0x801c_581f;
const FS_IOC_FSSETXATTR: u32 = 0x401c_5820;
const FS_XFLAG_PROJINHERIT: u32 = 0x0000_0200;

#[repr(C)]
#[derive(Default)]
struct IfDqblk {
    bhardlimit: u64,
    bsoftlimit: u64,
    curspace: u64,
    ihardlimit: u64,
    isoftlimit: u64,
    curinodes: u64,
    btime: u64,
    itime: u64,
    valid: u32,
}

#[repr(C)]
#[derive(Default)]
struct IfDqinfo {
    bgrace: u64,
    igrace: u64,
    flags: u32,
    valid: u32,
}

#[repr(C)]
#[derive(Default)]
struct FsXattr {
    xflags: u32,
    extsize: u32,
    nextents: u32,
    projid: u32,
    cowextsize: u32,
    pad: [u8; 8],
}

/// QCMD(cmd, PRJQUOTA) aus <sys/quota.h>.
fn qcmd(cmd: i32) -> i32 {
    (((cmd as u32) << 8) | PRJQUOTA as u32) as i32
}

fn open_dir(path: &Path) -> Result<OwnedFd> {
    let c = CString::new(path.as_os_str().as_bytes())?;
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        bail!(
            "{} öffnen: {}",
            path.display(),
            std::io::Error::last_os_error()
        );
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn quotactl_fd(fd: &OwnedFd, cmd: i32, id: u32, addr: *mut libc::c_void) -> std::io::Result<()> {
    let rc = unsafe { libc::syscall(SYS_QUOTACTL_FD, fd.as_raw_fd(), qcmd(cmd), id, addr) };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Sind Projekt-Quotas auf dem Dateisystem von `dir` aktiv?
pub fn kernel_available(dir: &Path) -> bool {
    let Ok(fd) = open_dir(dir) else { return false };
    let mut info = IfDqinfo::default();
    quotactl_fd(&fd, Q_GETINFO, 0, (&mut info as *mut IfDqinfo).cast()).is_ok()
}

fn set_projid_fd(fd: i32, projid: u32, inherit: bool) -> std::io::Result<()> {
    let mut x = FsXattr::default();
    if unsafe { libc::ioctl(fd, FS_IOC_FSGETXATTR as libc::Ioctl, &mut x) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if x.projid == projid && (!inherit || x.xflags & FS_XFLAG_PROJINHERIT != 0) {
        return Ok(());
    }
    x.projid = projid;
    if inherit {
        x.xflags |= FS_XFLAG_PROJINHERIT;
    }
    if unsafe { libc::ioctl(fd, FS_IOC_FSSETXATTR as libc::Ioctl, &x) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Ordnet ein Server-Verzeichnis (samt vorhandenem Inhalt) einer Projekt-ID zu. Neue Dateien
/// erben sie automatisch (PROJINHERIT). Folgt nie Symlinks.
pub fn assign(dir: &Path, projid: u32) -> Result<()> {
    fn walk(dir: &OwnedFd, projid: u32, depth: u32) -> Result<()> {
        set_projid_fd(dir.as_raw_fd(), projid, true)?;
        if depth > 256 {
            return Ok(());
        }
        for e in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let e = e?;
            let Ok(t) = e.file_type() else { continue };
            let name = CString::new(e.file_name().as_bytes())?;
            if t.is_dir() {
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                if fd >= 0 {
                    walk(&unsafe { OwnedFd::from_raw_fd(fd) }, projid, depth + 1)?;
                }
            } else if t.is_file() {
                // O_PATH genügt nicht für das ioctl; O_NONBLOCK + Typprüfung über file_type oben.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                    )
                };
                if fd >= 0 {
                    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
                    let _ = set_projid_fd(fd.as_raw_fd(), projid, false);
                }
            }
        }
        Ok(())
    }
    walk(&open_dir(dir)?, projid, 0)
}

/// Setzt die harte Grenze (0 = unbegrenzt). Zusätzlich eine großzügige Inode-Grenze, damit
/// niemand das Dateisystem mit Millionen leerer Dateien lahmlegt.
pub fn set_limit(dir: &Path, projid: u32, limit_bytes: u64) -> Result<()> {
    let fd = open_dir(dir)?;
    let mut q = IfDqblk {
        bhardlimit: limit_bytes.div_ceil(1024),
        bsoftlimit: 0,
        ihardlimit: if limit_bytes == 0 {
            0
        } else {
            (limit_bytes / 4096).clamp(100_000, 20_000_000)
        },
        valid: QIF_BLIMITS | QIF_ILIMITS,
        ..Default::default()
    };
    quotactl_fd(&fd, Q_SETQUOTA, projid, (&mut q as *mut IfDqblk).cast())?;
    Ok(())
}

/// Belegung laut Kernel (Bytes).
pub fn kernel_usage(dir: &Path, projid: u32) -> Result<u64> {
    let fd = open_dir(dir)?;
    let mut q = IfDqblk::default();
    quotactl_fd(&fd, Q_GETQUOTA, projid, (&mut q as *mut IfDqblk).cast())?;
    Ok(q.curspace)
}

/// Tiefer verschachtelte Ordner zählt die Messung nicht – der Server gilt dann als voll.
pub const MAX_DEPTH: u32 = 256;
pub const TOO_DEEP: &str = "Ordner zu tief verschachtelt";

/// Belegung durch Zählen (tatsächlich belegte Blöcke, Hardlinks einmal, ohne Symlinks zu folgen).
pub fn measure(dir: &Path) -> Result<u64> {
    fn walk(dir: &OwnedFd, seen: &mut HashSet<(u64, u64)>, depth: u32) -> Result<u64> {
        use std::os::unix::fs::MetadataExt;
        let mut total = 0u64;
        if depth > MAX_DEPTH {
            // Nicht einfach 0 zählen: sonst ließen sich darunter beliebig viele Daten verstecken.
            anyhow::bail!(TOO_DEEP);
        }
        for e in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let Ok(e) = e else { continue };
            let Ok(meta) = e.metadata() else { continue }; // lstat
            if meta.nlink() > 1 && !meta.is_dir() && !seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
            total += meta.blocks() * 512;
            if meta.is_dir() {
                let name = CString::new(e.file_name().as_bytes())?;
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                if fd >= 0 {
                    total += walk(&unsafe { OwnedFd::from_raw_fd(fd) }, seen, depth + 1)?;
                }
            }
        }
        Ok(total)
    }
    let fd = open_dir(dir)?;
    walk(&fd, &mut HashSet::new(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_command_encoding() {
        assert_eq!(qcmd(Q_GETQUOTA) as u32, 0x8000_0702);
        assert_eq!(qcmd(Q_SETQUOTA) as u32, 0x8000_0802);
    }

    #[test]
    fn measures_without_following_symlinks() {
        let base = std::env::temp_dir().join(format!("nf-quota-{}", std::process::id()));
        let (vol, outside) = (base.join("vol"), base.join("draussen"));
        std::fs::create_dir_all(vol.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(vol.join("sub/a.bin"), vec![1u8; 200_000]).unwrap();
        std::fs::write(outside.join("gross.bin"), vec![1u8; 5_000_000]).unwrap();
        std::os::unix::fs::symlink(&outside, vol.join("link")).unwrap();
        std::fs::hard_link(vol.join("sub/a.bin"), vol.join("hardlink.bin")).unwrap();
        let used = measure(&vol).unwrap();
        assert!((200_000..1_000_000).contains(&used), "gezählt: {used}"); // Symlink-Ziel und Hardlink nicht doppelt
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Echter Kernel-Test: `NF_QUOTA_DIR` muss auf ein Dateisystem mit aktiven Projekt-Quotas zeigen
    /// (z. B. ext4-Loop-Image mit `-O quota,project` und Mount-Option `prjquota`). Als root ausführen.
    #[test]
    #[ignore]
    fn kernel_quota_enforced() {
        let base = std::path::PathBuf::from(std::env::var("NF_QUOTA_DIR").expect("NF_QUOTA_DIR"));
        assert!(kernel_available(&base), "Projekt-Quotas nicht aktiv");
        let dir = base.join("srv");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("vorher.bin"), vec![0u8; 100_000]).unwrap();
        assign(&dir, 4242).unwrap();
        set_limit(&dir, 4242, 1024 * 1024).unwrap();
        assert!(kernel_usage(&dir, 4242).unwrap() >= 100_000);
        // Schreiben wie ein Gameserver: eigene UID, keine Capabilities (root mit CAP_SYS_RESOURCE
        // ignoriert Quotas absichtlich).
        std::os::unix::fs::chown(&dir, Some(65534), Some(65534)).unwrap();
        let write_as_user = |name: &str, mb: u32| {
            std::process::Command::new("setpriv")
                .args([
                    "--reuid=65534",
                    "--regid=65534",
                    "--clear-groups",
                    "--inh-caps=-all",
                    "--bounding-set=-all",
                    "dd",
                    "if=/dev/zero",
                ])
                .arg(format!("of={}", dir.join(name).display()))
                .args(["bs=1M", &format!("count={mb}"), "status=none"])
                .output()
                .unwrap()
        };
        let out = write_as_user("zu-gross.bin", 3);
        assert!(!out.status.success(), "muss am Limit scheitern");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("quota"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(kernel_usage(&dir, 4242).unwrap() <= 1024 * 1024 + 4096);
        let _ = std::fs::remove_file(dir.join("zu-gross.bin"));
        set_limit(&dir, 4242, 0).unwrap();
        assert!(
            write_as_user("jetzt-gross.bin", 3).status.success(),
            "ohne Limit muss es gehen"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
