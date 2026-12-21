//! Datei-Cache begrenzen. Linux nutzt freien RAM als Zwischenspeicher für Dateien (Welten,
//! Backups, Logs) und gibt ihn erst frei, wenn ein Programm den Platz braucht. Für die Gameserver
//! ist das harmlos – aber läuft der Node als VM (z. B. unter Proxmox), zählt der Host diesen Cache
//! als belegten RAM.
//!
//! Ist eine Grenze gesetzt, baut der Node nur den **Überschuss** ab, und zwar die am längsten nicht
//! benutzten Dateien zuerst (cgroup v2 `memory.reclaim`, Kernel ab 5.19). Was gerade gespielt wird,
//! bleibt im RAM. Abgebaut wird:
//! - ohne Swap auf dem Host: im ganzen System (dann kann nur Datei-Cache weichen),
//! - mit Swap: nur beim Node selbst (Backups, Umzüge, Images) und bei den Gameservern – deren
//!   Arbeitsspeicher wird dabei nicht ausgelagert, solange sie keinen Swap gebucht haben.
//!
//! Nur auf alten Kerneln ohne `memory.reclaim` wirft der Node den sauberen Cache komplett weg
//! (höchstens alle 5 Minuten). Ungespeicherte Daten bleiben immer unberührt.

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// Standard: höchstens die Hälfte des RAMs als Cache.
pub const DEFAULT_PERCENT: u8 = 50;
const CGROUP_ROOT: &str = "/sys/fs/cgroup";
const SLICE: &str = "/sys/fs/cgroup/nexoforge.slice";
/// So oft wird geprüft und nachgeregelt.
const TICK: Duration = Duration::from_secs(15);
/// Höchstens so viel pro Runde abbauen – sanft statt auf einen Schlag.
const STEP: u64 = 1 << 30;
/// Kleinere Überschüsse lohnen sich nicht.
const MIN_EXCESS: u64 = 32 << 20;
/// Notlösung ohne `memory.reclaim`: höchstens so oft alles wegwerfen.
const FALLBACK_GAP: Duration = Duration::from_secs(300);

static LIMIT: AtomicU8 = AtomicU8::new(DEFAULT_PERCENT);

fn file(data_root: &Path) -> PathBuf {
    data_root.join("cache_limit")
}

/// Gültig sind 0 (aus) und 10–90 %.
pub fn valid(percent: u8) -> bool {
    percent == 0 || (10..=90).contains(&percent)
}

pub fn limit() -> u8 {
    LIMIT.load(Ordering::Relaxed)
}

/// Gespeicherte Grenze laden (fehlt die Datei: Standard).
pub fn load(data_root: &Path) {
    if let Some(p) = std::fs::read_to_string(file(data_root)).ok().and_then(|s| s.trim().parse::<u8>().ok()).filter(|p| valid(*p)) {
        LIMIT.store(p, Ordering::Relaxed);
    }
}

pub fn set(data_root: &Path, percent: u8) -> anyhow::Result<()> {
    anyhow::ensure!(valid(percent), "Cache-Grenze: 0 (aus) oder 10–90 %");
    let path = file(data_root);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, percent.to_string())?;
    std::fs::rename(&tmp, &path)?;
    LIMIT.store(percent, Ordering::Relaxed);
    Ok(())
}

/// Eine fertig geschriebene Datei (z. B. ein Backup-Archiv) nicht im Cache behalten. Vorher mit
/// `sync_all` speichern – nur gespeicherte Seiten kann der Kernel wegwerfen.
pub fn forget(f: &impl AsRawFd) {
    // SAFETY: gültiger Dateideskriptor, posix_fadvise ändert nur Cache-Hinweise.
    unsafe {
        libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
}

fn meminfo_kb(meminfo: &str, name: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix(name)?.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .unwrap_or(0)
}

/// (Cache, RAM gesamt) in kB. Cache = Dateien + Puffer ohne gemeinsamen Speicher (tmpfs, Shmem),
/// denn den kann der Kernel nicht einfach wegwerfen.
pub fn usage_kb(meminfo: &str) -> (u64, u64) {
    let cache = (meminfo_kb(meminfo, "Cached:") + meminfo_kb(meminfo, "Buffers:")).saturating_sub(meminfo_kb(meminfo, "Shmem:"));
    (cache, meminfo_kb(meminfo, "MemTotal:"))
}

/// Wie viele Bytes Cache über der Grenze liegen (0 = nichts zu tun).
fn excess_bytes(cache_kb: u64, total_kb: u64, percent: u8) -> u64 {
    if percent == 0 || total_kb == 0 {
        return 0;
    }
    cache_kb.saturating_sub(total_kb * percent as u64 / 100) * 1024
}

/// Eigene cgroup des Node-Dienstes (dort landet der Cache von Backups, Umzügen und Images).
fn own_cgroup() -> Option<PathBuf> {
    let line = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = line.lines().find_map(|l| l.strip_prefix("0::"))?.trim();
    (rel != "/" && !rel.is_empty()).then(|| Path::new(CGROUP_ROOT).join(rel.trim_start_matches('/')))
}

/// Datei-Cache einer cgroup in Bytes.
fn cgroup_file_bytes(dir: &Path) -> u64 {
    std::fs::read_to_string(dir.join("memory.stat"))
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("file ")?.trim().parse().ok()))
        .unwrap_or(0)
}

enum Reclaim {
    Done,
    Unsupported,
}

/// Bis zu `bytes` aus der cgroup abbauen (kälteste Seiten zuerst). EAGAIN heißt: nicht alles
/// geschafft – auch in Ordnung.
fn reclaim(dir: &Path, bytes: u64) -> Reclaim {
    match std::fs::write(dir.join("memory.reclaim"), bytes.to_string()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Reclaim::Unsupported,
        _ => Reclaim::Done,
    }
}

fn read_meminfo() -> String {
    std::fs::read_to_string("/proc/meminfo").unwrap_or_default()
}

/// Eine Runde: Überschuss sanft abbauen. Gibt `false` zurück, wenn der Kernel kein
/// `memory.reclaim` kennt.
fn regulate(percent: u8) -> bool {
    let m = read_meminfo();
    let (cache, total) = usage_kb(&m);
    let excess = excess_bytes(cache, total, percent);
    if excess < MIN_EXCESS {
        return true;
    }
    let mut want = excess.min(STEP);
    let mut before = cache;
    // Ohne Swap kann im ganzen System nur Datei-Cache weichen – dann dort abbauen.
    let targets: Vec<PathBuf> = if meminfo_kb(&m, "SwapTotal:") == 0 {
        vec![PathBuf::from(CGROUP_ROOT)]
    } else {
        own_cgroup().into_iter().chain([PathBuf::from(SLICE)]).filter(|d| d.exists()).collect()
    };
    for dir in targets {
        let have = if dir == Path::new(CGROUP_ROOT) { want } else { cgroup_file_bytes(&dir) };
        let amount = want.min(have);
        if amount < MIN_EXCESS {
            continue;
        }
        if let Reclaim::Unsupported = reclaim(&dir, amount) {
            return false;
        }
        let (after, _) = usage_kb(&read_meminfo());
        let freed = before.saturating_sub(after) * 1024;
        before = after;
        tracing::debug!(cgroup = %dir.display(), mb = freed >> 20, "Datei-Cache abgebaut");
        want = want.saturating_sub(freed);
        if want < MIN_EXCESS {
            break;
        }
    }
    true
}

/// Notlösung für alte Kernel: sauberen Cache komplett wegwerfen.
fn drop_all() -> std::io::Result<()> {
    std::fs::write("/proc/sys/vm/drop_caches", "1")
}

pub fn spawn() {
    tokio::spawn(async {
        let mut fallback: Option<Instant> = None;
        let mut supported = true;
        let mut warned = false;
        loop {
            tokio::time::sleep(TICK).await;
            let percent = limit();
            if percent == 0 {
                continue;
            }
            if supported {
                supported = tokio::task::spawn_blocking(move || regulate(percent)).await.unwrap_or(true);
                if supported {
                    continue;
                }
                tracing::info!("Kernel ohne memory.reclaim – Cache-Grenze arbeitet mit Freigeben (höchstens alle 5 Minuten)");
            }
            let (cache, total) = usage_kb(&read_meminfo());
            if excess_bytes(cache, total, percent) < MIN_EXCESS || fallback.is_some_and(|l| l.elapsed() < FALLBACK_GAP) {
                continue;
            }
            fallback = Some(Instant::now());
            match tokio::task::spawn_blocking(drop_all).await {
                Ok(Ok(())) => tracing::info!(limit = percent, before_mb = cache / 1024, "Datei-Cache freigegeben"),
                Ok(Err(e)) if !warned => {
                    warned = true;
                    tracing::warn!("Datei-Cache lässt sich nicht freigeben (läuft der Node in einem Container?): {e}");
                }
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_limits_cache() {
        let m = "MemTotal:       8000000 kB\nMemFree:  100000 kB\nBuffers:  200000 kB\nCached:  5000000 kB\nShmem:  200000 kB\nSwapTotal: 0 kB\n";
        assert_eq!(usage_kb(m), (5_000_000, 8_000_000));
        // 50 % von 8 GB = 4 GB erlaubt → 1 GB (in kB × 1024) zu viel.
        assert_eq!(excess_bytes(5_000_000, 8_000_000, 50), 1_000_000 * 1024);
        assert_eq!(excess_bytes(3_000_000, 8_000_000, 50), 0);
        assert_eq!(excess_bytes(7_000_000, 8_000_000, 0), 0);
        assert!(valid(0) && valid(10) && valid(90) && !valid(5) && !valid(95));
    }
}
