//! AppArmor-Profil für Gameserver-Container (Schutzniveau wie Dockers `docker-default`).
//!
//! Ergänzt Namespaces, seccomp und fehlende Capabilities um eine Mandatory-Access-Control-Schicht:
//! keine Mounts, kein Schreiben in kritische Bereiche von /proc und /sys, kein Zugriff auf
//! Kernel-Speicher oder Firmware – selbst wenn ein Prozess im Container root-Rechte erlangt.

use anyhow::{bail, Context, Result};
use std::path::Path;

pub const PROFILE: &str = "nexoforge-default";
const PROFILE_PATH: &str = "/etc/apparmor.d/nexoforge-default";

const PROFILE_TEXT: &str = r#"# NexoraGamePanel – AppArmor-Profil für Gameserver (wird vom Node-Daemon verwaltet)
#include <tunables/global>

profile nexoforge-default flags=(attach_disconnected,mediate_deleted) {
  #include <abstractions/base>

  # Nur übliche Socket-Arten (Unix, IPv4, IPv6, Netlink). Exotische Kernel-Protokolle
  # (AF_PACKET, AF_ALG, AF_VSOCK, AF_TIPC …) sind häufige Ausbruchswege und für Gameserver unnötig.
  network unix,
  network inet,
  network inet6,
  network netlink,
  capability,
  file,
  umount,

  # Der Daemon (unbeschränkt) darf Signale senden; Prozesse im Container untereinander auch.
  signal (receive) peer=unconfined,
  signal (send,receive) peer=nexoforge-default,

  # /proc: nur eigene Prozessdaten und /proc/sys/kernel/shm* beschreibbar.
  deny @{PROC}/* w,
  deny @{PROC}/{[^1-9],[^1-9][^0-9],[^1-9s][^0-9y][^0-9s],[^1-9][^0-9][^0-9][^0-9/]*}/** w,
  deny @{PROC}/sys/[^k]** w,
  deny @{PROC}/sys/kernel/{?,??,[^s][^h][^m]**} w,
  deny @{PROC}/sysrq-trigger rwklx,
  deny @{PROC}/kcore rwklx,

  deny mount,

  # /sys: nur lesend, Firmware und Sicherheitsmodule gar nicht.
  deny /sys/[^f]*/** wklx,
  deny /sys/f[^s]*/** wklx,
  deny /sys/fs/[^c]*/** wklx,
  deny /sys/fs/c[^g]*/** wklx,
  deny /sys/fs/cg[^r]*/** wklx,
  deny /sys/firmware/** rwklx,
  deny /sys/devices/virtual/powercap/** rwklx,
  deny /sys/kernel/security/** rwklx,

  ptrace (trace,read,tracedby,readby) peer=nexoforge-default,
}
"#;

/// Ist AppArmor im Kernel aktiv und das Werkzeug vorhanden?
pub fn available() -> bool {
    let enabled = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|v| v.trim() == "Y");
    enabled
        && (Path::new("/sbin/apparmor_parser").exists()
            || Path::new("/usr/sbin/apparmor_parser").exists())
}

/// Schreibt das Profil und lädt es in den Kernel (idempotent).
pub fn install() -> Result<()> {
    if !available() {
        bail!("AppArmor ist nicht aktiv");
    }
    std::fs::write(PROFILE_PATH, PROFILE_TEXT).context("Profil schreiben")?;
    let out = std::process::Command::new("apparmor_parser")
        .args(["--replace", "--skip-cache", PROFILE_PATH])
        .output()
        .context("apparmor_parser")?;
    if !out.status.success() {
        bail!(
            "Profil laden: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}
