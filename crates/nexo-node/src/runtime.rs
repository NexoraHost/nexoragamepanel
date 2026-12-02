//! Container-Runtime ohne Docker-Daemon.
//!
//! Pro Container wird ein OCI-Bundle erzeugt: Root-Dateisystem = overlayfs aus den
//! (gemeinsam genutzten, unveränderten) Image-Layern, darüber eine kleine, flüchtige
//! Schreibschicht. Gestartet wird direkt mit `crun`; Limits laufen über cgroups v2
//! (systemd-Scope `nexo-<id>.scope` in `nexoforge.slice`). Der Daemon ist selbst der
//! Supervisor und hält stdin/stdout des Gameservers.

use crate::image::ImageInfo;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    ffi::CString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::{Child, Command};

#[derive(Debug, Clone, Serialize)]
pub struct HostInfo {
    pub cgroup_v2: bool,
    pub kvm: bool,
    pub oci_runtime: Option<String>,
    pub cpus: usize,
    pub memory_mb: u64,
    /// Prozessor laut /proc/cpuinfo, z. B. „AMD Ryzen 9 7950X 16-Core Processor“.
    pub cpu_model: String,
    /// Höchster bekannter Takt in MHz (Turbo laut cpufreq, sonst aus dem Modellnamen oder
    /// dem gemeldeten Takt – in VMs oft nur der Basistakt). 0 = unbekannt.
    pub cpu_mhz: u32,
    /// Woher der Takt stammt: `cpufreq` (Turbo), `model` (Name), `current` (gemeldet), `unknown`.
    pub cpu_mhz_source: &'static str,
}

/// Erkennt Prozessor und Takt aus /proc/cpuinfo und optional cpufreq (`cpuinfo_max_freq` in kHz).
pub fn parse_cpu(cpuinfo: &str, max_freq_khz: Option<u64>) -> (String, u32, &'static str) {
    fn field<'a>(cpuinfo: &'a str, name: &'a str) -> impl Iterator<Item = String> + 'a {
        cpuinfo.lines().filter_map(move |l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == name).then(|| v.trim().to_string())
        })
    }
    let model = field(cpuinfo, "model name")
        .next()
        .or_else(|| field(cpuinfo, "Model").next())
        .unwrap_or_default();
    let model = model.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(khz) = max_freq_khz.filter(|k| *k > 100_000) {
        return (model, (khz / 1000) as u32, "cpufreq");
    }
    // Intel-Namen enthalten den Basistakt: „… CPU @ 3.60GHz“.
    if let Some(ghz) = model
        .rsplit_once('@')
        .and_then(|(_, t)| t.trim().trim_end_matches("GHz").trim().parse::<f64>().ok())
    {
        if (0.5..10.0).contains(&ghz) {
            return (model, (ghz * 1000.0).round() as u32, "model");
        }
    }
    let current = field(cpuinfo, "cpu MHz")
        .filter_map(|v| v.parse::<f64>().ok())
        .fold(0.0_f64, f64::max);
    if current > 100.0 {
        return (model, current.round() as u32, "current");
    }
    (model, 0, "unknown")
}

impl HostInfo {
    pub fn detect(crun: &Path) -> Self {
        let memory_mb = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| {
                m.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            })
            .map(|kb| kb / 1024)
            .unwrap_or(0);
        let max_khz =
            std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
                .ok()
                .and_then(|v| v.trim().parse().ok());
        let (cpu_model, cpu_mhz, cpu_mhz_source) = parse_cpu(
            &std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default(),
            max_khz,
        );
        Self {
            cgroup_v2: Path::new("/sys/fs/cgroup/cgroup.controllers").exists(),
            kvm: Path::new("/dev/kvm").exists(),
            oci_runtime: crun.exists().then(|| crun.display().to_string()),
            cpus: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
            memory_mb,
            cpu_model,
            cpu_mhz,
            cpu_mhz_source,
        }
    }
}

/// Ressourcenlimits eines Gameservers (abgebildet auf cgroups v2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    /// Prozent eines Kerns (200 = 2 Kerne), 0 = unbegrenzt.
    #[serde(default)]
    pub cpu_percent: u32,
    pub memory_mb: u64,
    #[serde(default)]
    pub swap_mb: u64,
    #[serde(default = "default_io_weight")]
    pub io_weight: u16,
    #[serde(default = "default_pids")]
    pub pids_max: u32,
    /// Feste CPU-Kerne (cpuset), z. B. "2-3" – sorgt für stabile Tickrates.
    #[serde(default)]
    pub cpuset: Option<String>,
    /// Plattenplatz in MB, 0 = unbegrenzt (Kernel-Quota bzw. Messung, siehe quota.rs).
    #[serde(default)]
    pub disk_mb: u64,
}

impl Limits {
    /// Unterscheiden sich die Grenzen, die im laufenden Container wirken?
    pub fn limits_differ(&self, o: &Limits) -> bool {
        (
            self.memory_mb,
            self.swap_mb,
            self.cpu_percent,
            self.pids_max,
            self.io_weight,
            &self.cpuset,
            self.disk_mb,
        ) != (
            o.memory_mb,
            o.swap_mb,
            o.cpu_percent,
            o.pids_max,
            o.io_weight,
            &o.cpuset,
            o.disk_mb,
        )
    }
}

fn default_io_weight() -> u16 {
    // OCI-Skala 10–1000, crun rechnet 1 + (w-10)*9999/990 um: 20 ≈ io.weight 102,
    // also gleichauf mit Systemdiensten (100) – SSH und Daemon bleiben bei Plattenlast bedienbar.
    20
}
fn default_pids() -> u32 {
    4096
}

pub struct BindMount {
    pub source: PathBuf,
    pub destination: String,
    pub readonly: bool,
}

pub struct ContainerSpec<'a> {
    pub id: &'a str,
    pub image: &'a ImageInfo,
    pub args: Vec<String>,
    pub env: Vec<String>,
    pub cwd: String,
    pub uid: u32,
    pub gid: u32,
    pub mounts: Vec<BindMount>,
    pub limits: &'a Limits,
    /// Installations-Container: root mit Standard-Capabilities, beschreibbares Root-FS.
    pub installer: bool,
    /// Eigener Netzwerk-Namespace (`/run/netns/…`); `None` = Host-Netz.
    pub netns: Option<String>,
    /// IPv4 des Containers (Bridge-Modus); landet mit dem Hostnamen in `/etc/hosts`.
    pub ip: Option<std::net::Ipv4Addr>,
}

/// Rechte des Installations-Containers: genug für Paketmanager und Entpacken, aber ohne
/// Raw-Sockets (ARP-/IP-Spoofing), ohne Geräte anlegen und ohne Datei-Capabilities.
const INSTALLER_CAPS: &[&str] = &[
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_FSETID",
    "CAP_FOWNER",
    "CAP_SETGID",
    "CAP_SETUID",
    "CAP_NET_BIND_SERVICE",
    "CAP_KILL",
];

fn container_hostname(id: &str) -> String {
    format!("nexo-{}", &id[..id.len().min(12)])
}

pub struct Runtime {
    crun: PathBuf,
    run_root: PathBuf,
    /// AppArmor-Profil für alle Container (None, wenn AppArmor nicht verfügbar).
    apparmor: Option<String>,
}

impl Runtime {
    pub fn new(crun: PathBuf, run_root: PathBuf, apparmor: Option<String>) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        // Bundles enthalten config.json mit allen Umgebungsvariablen → nur root.
        std::fs::create_dir_all(&run_root)?;
        for dir in [run_root.as_path(), run_root.parent().unwrap_or(&run_root)] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            crun,
            run_root,
            apparmor,
        })
    }

    fn bundle_dir(&self, id: &str) -> PathBuf {
        self.run_root.join(id)
    }

    /// cgroup-Verzeichnis eines laufenden Containers (für Statistiken).
    pub fn cgroup_dir(id: &str) -> PathBuf {
        PathBuf::from(format!("/sys/fs/cgroup/nexoforge.slice/nexo-{id}.scope"))
    }

    /// Erstellt Overlay-Root-FS und `config.json`.
    pub fn prepare(&self, spec: &ContainerSpec) -> Result<PathBuf> {
        let bundle = self.bundle_dir(spec.id);
        self.teardown_mount(&bundle);
        let _ = std::fs::remove_dir_all(&bundle);
        for d in ["upper", "work", "rootfs"] {
            std::fs::create_dir_all(bundle.join(d))?;
        }
        if spec.image.layers.is_empty() {
            bail!("Image hat keine Layer");
        }
        // Oberste Schicht zuerst. Images können dieselbe Schicht mehrfach enthalten
        // (z. B. die leere Schicht); overlayfs verbietet doppelte Pfade. Das oberste
        // Vorkommen genügt, da es dieselben Änderungen erneut anwendet.
        let mut seen = std::collections::HashSet::new();
        let lower = spec
            .image
            .layers
            .iter()
            .rev()
            .filter(|p| seen.insert(p.as_path()))
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        let opts = format!(
            "lowerdir={lower},upperdir={},workdir={}",
            bundle.join("upper").display(),
            bundle.join("work").display()
        );
        mount_overlay(&bundle.join("rootfs"), &opts)?;

        std::fs::write(bundle.join("resolv.conf"), crate::net::resolv_conf())?;
        // Wie Docker: der eigene Hostname muss auflösbar sein (Stationeers, Java getLocalHost u. a.).
        let self_ip = spec
            .ip
            .map(|i| i.to_string())
            .unwrap_or_else(|| "127.0.1.1".into());
        std::fs::write(
            bundle.join("hosts"),
            format!(
                "127.0.0.1\tlocalhost\n::1\tlocalhost ip6-localhost ip6-loopback\n{self_ip}\t{}\n",
                container_hostname(spec.id)
            ),
        )?;
        let tz = spec
            .env
            .iter()
            .find_map(|e| e.strip_prefix("TZ="))
            .filter(|t| !t.is_empty() && t.len() < 64 && !t.contains(['\n', '\0']))
            .unwrap_or("UTC");
        std::fs::write(bundle.join("timezone"), format!("{tz}\n"))?;
        // Benutzername für die Server-UID (Wine, SteamCMD, Java u. a. erwarten einen passwd-Eintrag).
        let root = crate::files::SafeRoot::new(bundle.join("rootfs"), 0, 0);
        let (passwd, group) = identity_files(&root, spec.uid, spec.gid);
        std::fs::write(bundle.join("passwd"), passwd)?;
        std::fs::write(bundle.join("group"), group)?;
        let mut config = build_config(spec, &bundle);
        if let Some(profile) = &self.apparmor {
            config["process"]["apparmorProfile"] = json!(profile);
        }
        std::fs::write(
            bundle.join("config.json"),
            serde_json::to_vec_pretty(&config)?,
        )?;
        Ok(bundle)
    }

    /// crun-Aufruf, immer gegen den System-systemd (nie einen Benutzer-Manager einer Login-Sitzung).
    fn crun(&self) -> Command {
        let mut cmd = Command::new(&self.crun);
        cmd.env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_RUNTIME_DIR");
        cmd
    }

    /// Startet den Container im Vordergrund; stdin/stdout/stderr gehören dem Aufrufer.
    pub fn spawn(&self, id: &str) -> Result<Child> {
        self.crun()
            .arg("--systemd-cgroup")
            .arg("run")
            .arg("--bundle")
            .arg(self.bundle_dir(id))
            .arg(id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false)
            .spawn()
            .context("crun starten")
    }

    pub async fn kill(&self, id: &str, signal: &str) -> Result<()> {
        let out = self.crun().args(["kill", id, signal]).output().await?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            // Container ist schon weg (gerade von selbst beendet): Ziel erreicht, kein Fehler.
            if err.contains("No such file or directory") || err.contains("does not exist") {
                return Ok(());
            }
            bail!("Signal {signal} fehlgeschlagen: {}", err.trim());
        }
        Ok(())
    }
}

/// Harte Speichergrenze des Containers: gebuchter RAM plus Puffer (wie bei Wings). Programme wie
/// Java brauchen neben dem eigentlichen Arbeitsspeicher noch Platz für sich selbst (Code, Threads,
/// Puffer) – ohne Puffer beendet der Kernel den Server, sobald der gebuchte RAM wirklich voll ist.
pub fn container_memory_mb(memory_mb: u64) -> u64 {
    let pct = match memory_mb {
        0..=2048 => 15,
        2049..=4096 => 10,
        _ => 5,
    };
    memory_mb + memory_mb * pct / 100
}

/// Aufteilung des gebuchten RAMs für Java: Heap (Welt, Spielobjekte) und Reserve (Code der Mods,
/// übersetzter Maschinencode, Threads, Netzwerkpuffer – liegt außerhalb des Heaps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaMemory {
    pub heap_mb: u64,
    pub reserve_mb: u64,
}

/// Teilt den gebuchten RAM passend zum Server auf: Grundreserve (6 %, mind. 384 MB) plus so viel,
/// wie die installierten Mods/Plugins groß sind (ihr Code landet außerhalb des Heaps), plus das,
/// was der Server nach einem Speichermangel-Absturz dazugelernt hat. Der Heap behält mindestens
/// die Hälfte. Zusammen mit dem Puffer aus `container_memory_mb` bleibt so immer genug Luft.
/// `None` bei sehr kleinen Servern.
pub fn java_memory(memory_mb: u64, mods_mb: u64, learned_mb: u64) -> Option<JavaMemory> {
    if memory_mb < 768 {
        return None;
    }
    let reserve = ((memory_mb * 6 / 100).max(384) + mods_mb + learned_mb).clamp(384, memory_mb / 2);
    Some(JavaMemory {
        heap_mb: memory_mb - reserve,
        reserve_mb: reserve,
    })
}

/// Hat der Kernel in diesem Container gerade (letzte 2 Minuten) einen Prozess wegen vollem RAM
/// beendet? Steht im Kernel-Protokoll mit dem genauen Container – das cgroup-Verzeichnis selbst ist
/// nach dem Ende des letzten Prozesses schon weg (systemd räumt den Scope sofort ab).
pub fn oom_killed_recently(id: &str) -> bool {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let needle = format!("oom_memcg=/nexoforge.slice/nexo-{id}.scope");
    let Some(now_us) = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok())
        .map(|s| (s * 1e6) as u64)
    else {
        return false;
    };
    let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/kmsg")
    else {
        return false;
    };
    // Je read() genau ein Eintrag: „Priorität,Nummer,Zeit in µs,Flags;Text“. EAGAIN = Ende.
    let mut buf = vec![0u8; 8192];
    for _ in 0..200_000 {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let rec = String::from_utf8_lossy(&buf[..n]);
                let Some((head, text)) = rec.split_once(';') else {
                    continue;
                };
                let ts: u64 = head
                    .split(',')
                    .nth(2)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                if text.contains(&needle) && now_us.saturating_sub(ts) < 120_000_000 {
                    return true;
                }
            }
            // EPIPE: Eintrag wurde überschrieben, weiterlesen.
            Err(e) if e.raw_os_error() == Some(libc::EPIPE) => continue,
            Err(_) => break,
        }
    }
    false
}

/// Was nach einem Speichermangel-Absturz zusätzlich zurückgehalten wird (pro Absturz).
pub fn learn_step_mb(memory_mb: u64) -> u64 {
    (memory_mb * 5 / 100).max(256)
}

impl Runtime {
    /// Ändert die Grenzen eines LAUFENDEN Containers sofort (cgroups), ohne Neustart.
    pub async fn update_resources(&self, id: &str, l: &Limits) -> Result<()> {
        let limit_mb = container_memory_mb(l.memory_mb);
        let mem = if l.memory_mb > 0 {
            (limit_mb * 1024 * 1024) as i64
        } else {
            -1
        };
        let swap = if l.memory_mb > 0 {
            ((limit_mb + l.swap_mb) * 1024 * 1024) as i64
        } else {
            -1
        };
        let mut cpu = json!({ "period": 100_000, "quota": if l.cpu_percent > 0 { l.cpu_percent as i64 * 1000 } else { -1 } });
        if let Some(set) = &l.cpuset {
            cpu["cpus"] = json!(set);
        }
        let res = json!({
            "memory": { "limit": mem, "swap": swap },
            "cpu": cpu,
            "pids": { "limit": l.pids_max },
            "blockIO": { "weight": l.io_weight },
        });
        let file = self.bundle_dir(id).join("update.json");
        tokio::fs::write(&file, serde_json::to_vec(&res)?).await?;
        let out = self
            .crun()
            .arg("--systemd-cgroup")
            .args(["update", "--resources"])
            .arg(&file)
            .arg(id)
            .output()
            .await?;
        let _ = tokio::fs::remove_file(&file).await;
        if !out.status.success() {
            bail!(
                "Grenzen ändern: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    /// Räumt Container-Zustand, Overlay-Mount und Bundle auf.
    pub async fn cleanup(&self, id: &str) {
        let _ = self.crun().args(["delete", "--force", id]).output().await;
        let bundle = self.bundle_dir(id);
        self.teardown_mount(&bundle);
        let _ = tokio::fs::remove_dir_all(&bundle).await;
    }

    fn teardown_mount(&self, bundle: &Path) {
        let rootfs = bundle.join("rootfs");
        if let Ok(p) = CString::new(rootfs.as_os_str().as_bytes()) {
            unsafe { libc::umount2(p.as_ptr(), libc::MNT_DETACH) };
        }
    }
}

/// `/etc/passwd` und `/etc/group` des Images plus Eintrag „container“ für die Server-UID.
/// Gelesen wird ausschließlich innerhalb des Image-Dateisystems (ein Symlink im Image auf eine
/// Host-Datei wird nicht verfolgt).
pub fn identity_files(root: &crate::files::SafeRoot, uid: u32, gid: u32) -> (String, String) {
    let read = |p: &str| {
        root.read(p, 1024 * 1024)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    };
    let has_id = |text: &str, id: u32| {
        text.lines()
            .any(|l| l.split(':').nth(2).and_then(|v| v.parse::<u32>().ok()) == Some(id))
    };
    let mut passwd = read("etc/passwd");
    if passwd.is_empty() {
        passwd = "root:x:0:0:root:/root:/bin/sh\nnobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n".into();
    }
    let mut group = read("etc/group");
    if group.is_empty() {
        group = "root:x:0:\nnogroup:x:65534:\n".into();
    }
    for t in [&mut passwd, &mut group] {
        if !t.ends_with('\n') {
            t.push('\n');
        }
    }
    if uid != 0 && !has_id(&passwd, uid) {
        passwd.push_str(&format!(
            "container:x:{uid}:{gid}:Gameserver:/home/container:/bin/bash\n"
        ));
    }
    if gid != 0 && !has_id(&group, gid) {
        group.push_str(&format!("container:x:{gid}:\n"));
    }
    (passwd, group)
}

fn mount_overlay(target: &Path, opts: &str) -> Result<()> {
    if opts.len() >= 4000 {
        bail!(
            "zu viele Image-Layer für overlayfs ({} Bytes Optionen)",
            opts.len()
        );
    }
    let target_c = CString::new(target.as_os_str().as_bytes())?;
    let opts_c = CString::new(opts)?;
    let rc = unsafe {
        libc::mount(
            c"overlay".as_ptr(),
            target_c.as_ptr(),
            c"overlay".as_ptr(),
            libc::MS_NODEV | libc::MS_NOSUID,
            opts_c.as_ptr().cast(),
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("overlayfs mounten");
    }
    Ok(())
}

fn build_config(spec: &ContainerSpec, bundle: &Path) -> Value {
    let l = spec.limits;
    let caps: Vec<&str> = if spec.installer {
        INSTALLER_CAPS.to_vec()
    } else {
        vec![]
    };

    let mut mounts = vec![
        json!({"destination": "/proc", "type": "proc", "source": "proc"}),
        json!({"destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "noexec", "strictatime", "mode=755", "size=65536k"]}),
        json!({"destination": "/dev/pts", "type": "devpts", "source": "devpts", "options": ["nosuid", "noexec", "newinstance", "ptmxmode=0666", "mode=0620"]}),
        json!({"destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=262144k"]}),
        json!({"destination": "/dev/mqueue", "type": "mqueue", "source": "mqueue", "options": ["nosuid", "noexec", "nodev"]}),
        if spec.netns.is_some() {
            json!({"destination": "/sys", "type": "sysfs", "source": "sysfs", "options": ["nosuid", "noexec", "nodev", "ro"]})
        } else {
            // Host-Netz: sysfs kann nicht neu gemountet werden, daher read-only durchreichen.
            json!({"destination": "/sys", "type": "bind", "source": "/sys", "options": ["rbind", "nosuid", "noexec", "nodev", "ro"]})
        },
        json!({"destination": "/sys/fs/cgroup", "type": "cgroup", "source": "cgroup", "options": ["nosuid", "noexec", "nodev", "relatime", "ro"]}),
        json!({"destination": "/tmp", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "nodev", "mode=1777", "size=1048576k"]}),
        // X11-Socket-Ordner (root, Sticky-Bit) – Xvfb unter Wine (Windows-Spiele) braucht ihn und darf
        // ihn als normaler Benutzer nicht selbst anlegen.
        json!({"destination": "/tmp/.X11-unix", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "nodev", "noexec", "mode=1777", "size=1024k"]}),
        json!({"destination": "/etc/timezone", "type": "bind", "source": bundle.join("timezone"), "options": ["rbind", "ro"]}),
        json!({"destination": "/etc/resolv.conf", "type": "bind", "source": bundle.join("resolv.conf"), "options": ["rbind", "ro"]}),
        json!({"destination": "/etc/hosts", "type": "bind", "source": bundle.join("hosts"), "options": ["rbind", "ro"]}),
        json!({"destination": "/etc/passwd", "type": "bind", "source": bundle.join("passwd"), "options": ["rbind", "ro"]}),
        json!({"destination": "/etc/group", "type": "bind", "source": bundle.join("group"), "options": ["rbind", "ro"]}),
    ];
    for m in &spec.mounts {
        let mut opts = vec!["rbind", "nosuid", "nodev"];
        if m.readonly {
            opts.push("ro");
        }
        mounts.push(json!({"destination": m.destination, "type": "bind", "source": m.source, "options": opts}));
    }

    // Geräte ausdrücklich: alles verboten außer den üblichen harmlosen (wie bei Docker).
    let dev = |t: &str, major: i64, minor: i64| json!({"allow": true, "type": t, "major": major, "minor": minor, "access": "rwm"});
    let mut resources = json!({
        "pids": {"limit": l.pids_max},
        "blockIO": {"weight": l.io_weight},
        "devices": [
            {"allow": false, "access": "rwm"},
            dev("c", 1, 3), dev("c", 1, 5), dev("c", 1, 7), dev("c", 1, 8), dev("c", 1, 9),
            dev("c", 5, 0), dev("c", 5, 2), {"allow": true, "type": "c", "major": 136, "access": "rwm"}
        ],
    });
    if l.memory_mb > 0 {
        let mem = container_memory_mb(l.memory_mb) * 1024 * 1024;
        resources["memory"] = json!({"limit": mem, "swap": mem + l.swap_mb * 1024 * 1024});
    }
    let mut cpu = serde_json::Map::new();
    if l.cpu_percent > 0 {
        cpu.insert("period".into(), json!(100_000));
        cpu.insert("quota".into(), json!(l.cpu_percent as i64 * 1000));
    }
    if let Some(set) = &l.cpuset {
        cpu.insert("cpus".into(), json!(set));
    }
    if !cpu.is_empty() {
        resources["cpu"] = Value::Object(cpu);
    }

    let mut namespaces = vec![
        json!({"type": "pid"}),
        json!({"type": "ipc"}),
        json!({"type": "uts"}),
        json!({"type": "mount"}),
        json!({"type": "cgroup"}),
    ];
    if let Some(path) = &spec.netns {
        namespaces.push(json!({"type": "network", "path": path}));
    }

    json!({
        "ociVersion": "1.0.2",
        "process": {
            "terminal": false,
            "user": {"uid": spec.uid, "gid": spec.gid},
            "args": spec.args,
            "env": spec.env,
            "cwd": spec.cwd,
            "capabilities": {"bounding": caps, "effective": caps, "permitted": caps, "inheritable": [], "ambient": []},
            "rlimits": [{"type": "RLIMIT_NOFILE", "hard": 1048576u64, "soft": 1048576u64}],
            "noNewPrivileges": true,
            // Bei Speichermangel zuerst Gameserver beenden, nicht Daemon/SSH des Hosts.
            "oomScoreAdj": 500
        },
        "root": {"path": "rootfs", "readonly": !spec.installer},
        "hostname": container_hostname(spec.id),
        "mounts": mounts,
        "linux": {
            "namespaces": namespaces,
            "seccomp": seccomp_profile(),
            "cgroupsPath": format!("nexoforge.slice:nexo:{}", spec.id),
            "resources": resources,
            "maskedPaths": [
                "/proc/acpi", "/proc/asound", "/proc/kcore", "/proc/keys", "/proc/latency_stats", "/proc/timer_list",
                "/proc/timer_stats", "/proc/sched_debug", "/proc/scsi", "/sys/firmware", "/sys/devices/virtual/powercap"
            ],
            "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"]
        }
    })
}

/// Momentaufnahme der Ressourcennutzung aus cgroups v2.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CgroupStats {
    pub memory_bytes: u64,
    pub cpu_usage_usec: u64,
    pub pids: u64,
}

pub fn read_cgroup_stats(id: &str) -> Option<CgroupStats> {
    let dir = Runtime::cgroup_dir(id);
    let num = |f: &str| {
        std::fs::read_to_string(dir.join(f))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    };
    let cpu = std::fs::read_to_string(dir.join("cpu.stat"))
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("usage_usec ")?.trim().parse().ok())?;
    // Wie Docker/Wings: Datei-Cache, den der Kernel jederzeit freigeben kann, nicht als RAM zählen
    // (sonst wirkt jeder Server nach einer Weile „voll“).
    let inactive_file = std::fs::read_to_string(dir.join("memory.stat"))
        .ok()
        .and_then(|st| {
            st.lines()
                .find_map(|l| l.strip_prefix("inactive_file ")?.trim().parse::<u64>().ok())
        })
        .unwrap_or(0);
    let memory = num("memory.current")?.saturating_sub(inactive_file);
    Some(CgroupStats {
        memory_bytes: memory,
        cpu_usage_usec: cpu,
        pids: num("pids.current").unwrap_or(0),
    })
}

/// Syscalls, die Gameserver nie brauchen, die aber große Angriffsfläche im Kernel bieten
/// (Kernel-Module, eBPF, io_uring, Keyrings, Mounts, Namespaces, Zeit/Reboot …).
/// Ansatz: alles erlaubt außer dieser Liste – bricht keine Spiele, schließt die
/// typischen Ausbruchswege. Fehlende Capabilities blockieren viele davon zusätzlich.
const DENIED_SYSCALLS: &[&str] = &[
    "acct",
    "add_key",
    "bpf",
    "clock_adjtime",
    "clock_settime",
    "create_module",
    "delete_module",
    "finit_module",
    "fsconfig",
    "fsmount",
    "fsopen",
    "fspick",
    "get_kernel_syms",
    "init_module",
    "io_uring_enter",
    "io_uring_register",
    "io_uring_setup",
    "ioperm",
    "iopl",
    "kexec_file_load",
    "kexec_load",
    "keyctl",
    "lookup_dcookie",
    "mount",
    "mount_setattr",
    "move_mount",
    "name_to_handle_at",
    "nfsservctl",
    "open_by_handle_at",
    "open_tree",
    "perf_event_open",
    "pivot_root",
    "query_module",
    "quotactl",
    "reboot",
    "request_key",
    "setns",
    "settimeofday",
    "stime",
    "swapoff",
    "swapon",
    "syslog",
    "sysfs",
    "_sysctl",
    "umount",
    "umount2",
    "unshare",
    "uselib",
    "userfaultfd",
    "ustat",
    "vhangup",
    "vm86",
    "vm86old",
];

/// ioctl-Befehle, die Projekt-ID oder Datei-Flags ändern (FS_IOC_FSSETXATTR, FS_IOC_SETFLAGS,
/// FS_IOC32_SETFLAGS).
const IOCTL_DENIED: &[u64] = &[0x401c_5820, 0x4008_6602, 0x4004_6602];

/// clone()-Flags, die neue Namespaces erzeugen würden.
const CLONE_NS_FLAGS: &[u64] = &[
    0x0002_0000, // CLONE_NEWNS
    0x0200_0000, // CLONE_NEWCGROUP
    0x0400_0000, // CLONE_NEWUTS
    0x0800_0000, // CLONE_NEWIPC
    0x1000_0000, // CLONE_NEWUSER
    0x2000_0000, // CLONE_NEWPID
    0x4000_0000, // CLONE_NEWNET
];

fn seccomp_profile() -> Value {
    let arches: &[&str] = match std::env::consts::ARCH {
        "x86_64" => &["SCMP_ARCH_X86_64", "SCMP_ARCH_X86", "SCMP_ARCH_X32"],
        "aarch64" => &["SCMP_ARCH_AARCH64", "SCMP_ARCH_ARM"],
        _ => &[],
    };
    let mut rules = vec![
        json!({"names": DENIED_SYSCALLS, "action": "SCMP_ACT_ERRNO", "errnoRet": 1}),
        // clone3 kann nicht nach Flags gefiltert werden → ENOSYS, glibc fällt auf clone zurück.
        json!({"names": ["clone3"], "action": "SCMP_ACT_ERRNO", "errnoRet": 38}),
    ];
    // Quota-Projekt und Datei-Attribute nicht im Container ändern lassen: Ohne User-Namespace darf
    // der Besitzer einer Datei sonst ihre Projekt-ID setzen (`chattr -p`) – Daten landeten dann im
    // unbegrenzten Projekt 0 oder im Kontingent eines anderen Servers. Der Befehl ist nur 32 Bit
    // breit; die oberen Bits werden ausgeblendet, damit sie die Regel nicht umgehen.
    for cmd in IOCTL_DENIED {
        rules.push(json!({
            "names": ["ioctl"],
            "action": "SCMP_ACT_ERRNO",
            "errnoRet": 1,
            "args": [{"index": 1, "value": 0xffff_ffffu64, "valueTwo": cmd, "op": "SCMP_CMP_MASKED_EQ"}]
        }));
    }
    // Hinweis: Socket-Arten werden NICHT hier gefiltert – 32-Bit-Programme (SteamCMD, Source-Server,
    // Wine) rufen Netzwerkfunktionen über socketcall() auf, ein Argument-Filter träfe dort die
    // falschen Aufrufe. Die Beschränkung auf übliche Socket-Arten übernimmt AppArmor.
    for flag in CLONE_NS_FLAGS {
        rules.push(json!({
            "names": ["clone"],
            "action": "SCMP_ACT_ERRNO",
            "errnoRet": 1,
            "args": [{"index": 0, "value": flag, "valueTwo": flag, "op": "SCMP_CMP_MASKED_EQ"}]
        }));
    }
    json!({"defaultAction": "SCMP_ACT_ALLOW", "architectures": arches, "syscalls": rules})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cpu_and_clock() {
        let intel = "processor\t: 0\nmodel name\t: Intel(R) Xeon(R) E-2288G CPU @ 3.70GHz\ncpu MHz\t\t: 1200.000\n";
        assert_eq!(
            parse_cpu(intel, Some(5_000_000)),
            (
                "Intel(R) Xeon(R) E-2288G CPU @ 3.70GHz".into(),
                5000,
                "cpufreq"
            )
        );
        assert_eq!(parse_cpu(intel, None).1, 3700, "Basistakt aus dem Namen");
        let amd = "model name\t: AMD Ryzen 9 7950X 16-Core Processor\ncpu MHz\t\t: 4499.512\nmodel name\t: AMD Ryzen 9 7950X 16-Core Processor\ncpu MHz\t\t: 5702.100\n";
        assert_eq!(
            parse_cpu(amd, None),
            (
                "AMD Ryzen 9 7950X 16-Core Processor".into(),
                5702,
                "current"
            )
        );
        assert_eq!(
            parse_cpu("model name : QEMU Virtual CPU version 2.5+\n", None),
            ("QEMU Virtual CPU version 2.5+".into(), 0, "unknown")
        );
        assert_eq!(parse_cpu("", Some(0)).2, "unknown");
    }

    #[test]
    fn identity_files_safe_and_complete() {
        let base = std::env::temp_dir().join(format!("nf-id-{}", std::process::id()));
        std::fs::create_dir_all(base.join("etc")).unwrap();
        std::fs::write(base.join("etc/group"), "root:x:0:\n").unwrap();
        // Bösartiges Image: /etc/passwd zeigt auf eine Host-Datei.
        std::os::unix::fs::symlink("/etc/shadow", base.join("etc/passwd")).unwrap();
        let (p, g) = identity_files(
            &crate::files::SafeRoot::new(base.clone(), 0, 0),
            3000005,
            3000005,
        );
        assert!(
            !p.contains('$') && p.starts_with("root:x:0:0"),
            "Host-Datei darf nicht gelesen werden: {p}"
        );
        assert!(p.contains("container:x:3000005:3000005:Gameserver:/home/container:/bin/bash"));
        assert!(g.contains("root:x:0:") && g.contains("container:x:3000005:"));
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn java_gets_booked_ram_with_buffer() {
        // 32 GB, kaum Plugins: Java ~30 GB, Container 33,6 GB.
        assert_eq!(
            java_memory(32768, 50, 0),
            Some(JavaMemory {
                heap_mb: 30752,
                reserve_mb: 2016
            })
        );
        assert_eq!(container_memory_mb(32768), 34406);
        // Großes Modpack (1,2 GB Mods): mehr Reserve, weniger Heap.
        assert_eq!(java_memory(32768, 1200, 0).unwrap().reserve_mb, 3166);
        // Nach einem Speichermangel-Absturz: gelernt.
        assert_eq!(
            java_memory(32768, 1200, learn_step_mb(32768))
                .unwrap()
                .reserve_mb,
            3166 + 1638
        );
        assert_eq!(
            java_memory(2048, 0, 0),
            Some(JavaMemory {
                heap_mb: 1664,
                reserve_mb: 384
            })
        );
        assert_eq!(java_memory(512, 0, 0), None);
        // Heap behält immer mindestens die Hälfte.
        assert_eq!(java_memory(4096, 50_000, 0).unwrap().heap_mb, 2048);
        for m in [768u64, 1024, 2048, 4096, 6144, 16384, 65536, 131072] {
            let j = java_memory(m, 0, 0).unwrap();
            assert!(
                container_memory_mb(m) - j.heap_mb >= 384 + m * 5 / 100,
                "zu wenig Luft bei {m}"
            );
        }
    }
}
