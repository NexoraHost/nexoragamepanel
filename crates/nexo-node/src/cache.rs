//! Datei-Cache begrenzen. Linux nutzt freien RAM als Zwischenspeicher für Dateien (Welten,
//! Backups, Logs) und gibt ihn erst frei, wenn ein Programm den Platz braucht. Für die Gameserver
//! ist das harmlos – aber läuft der Node als VM (z. B. unter Proxmox), zählt der Host diesen Cache
//! als belegten RAM. Ist eine Grenze gesetzt, wirft der Node den sauberen (schon gespeicherten)
//! Cache weg, sobald er mehr als diesen Anteil vom RAM belegt. Ungespeicherte Daten bleiben unberührt.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// Standard: höchstens die Hälfte des RAMs als Cache.
pub const DEFAULT_PERCENT: u8 = 50;
/// Höchstens so oft aufräumen – sonst liest der Node dieselben Dateien ständig neu von der Platte.
const MIN_GAP: Duration = Duration::from_secs(300);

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

/// (Cache, RAM gesamt) in kB. Cache = Dateien + Puffer ohne gemeinsamen Speicher (tmpfs, Shmem),
/// denn den kann der Kernel nicht einfach wegwerfen.
pub fn usage_kb(meminfo: &str) -> (u64, u64) {
    let kb = |name: &str| {
        meminfo
            .lines()
            .find_map(|l| l.strip_prefix(name)?.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    let cache = (kb("Cached:") + kb("Buffers:")).saturating_sub(kb("Shmem:"));
    (cache, kb("MemTotal:"))
}

fn over(cache_kb: u64, total_kb: u64, percent: u8) -> bool {
    percent > 0 && total_kb > 0 && cache_kb * 100 > total_kb * percent as u64
}

/// Prüft jede halbe Minute und räumt höchstens alle 5 Minuten auf.
pub fn spawn() {
    tokio::spawn(async {
        let mut last: Option<Instant> = None;
        let mut warned = false;
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let percent = limit();
            let (cache, total) = usage_kb(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
            if !over(cache, total, percent) || last.is_some_and(|l| l.elapsed() < MIN_GAP) {
                continue;
            }
            last = Some(Instant::now());
            // 1 = nur den Datei-Cache (keine Verzeichnis-Einträge); schreibt nichts auf die Platte.
            match tokio::task::spawn_blocking(|| std::fs::write("/proc/sys/vm/drop_caches", "1")).await {
                Ok(Ok(())) => {
                    let (after, _) = usage_kb(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
                    tracing::info!(limit = percent, before_mb = cache / 1024, after_mb = after / 1024, "Datei-Cache freigegeben");
                }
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
        let m = "MemTotal:       8000000 kB\nMemFree:  100000 kB\nBuffers:  200000 kB\nCached:  5000000 kB\nShmem:  200000 kB\n";
        assert_eq!(usage_kb(m), (5_000_000, 8_000_000));
        assert!(over(5_000_000, 8_000_000, 50));
        assert!(!over(3_000_000, 8_000_000, 50));
        assert!(!over(7_000_000, 8_000_000, 0));
        assert!(valid(0) && valid(10) && valid(90) && !valid(5) && !valid(95));
    }
}
