//! „Läuft“-Erkennung über den Spielport.
//!
//! Ein Server gilt als bereit, sobald er im eigenen Netz-Namespace auf seinem Hauptport lauscht
//! (TCP LISTEN oder gebundenes UDP). Das funktioniert für jedes Spiel gleich und lässt sich nicht
//! durch Text in der Konsole vortäuschen. Die Erkennungstexte der Gems (`done_markers`) haben
//! Vorrang, weil sie den Moment „Welt fertig geladen“ oft genauer treffen; die Port-Prüfung
//! springt ein, wenn ein Gem keinen Text hat oder der Text nie kommt (z. B. nach einem
//! Spiel-Update mit geänderter Ausgabe).

use anyhow::{Context, Result};
use std::{collections::BTreeSet, os::fd::AsRawFd, path::Path};

/// Ports, auf denen in einem `/proc/…/net`-Verzeichnis gelauscht wird.
pub fn listening_ports(net_dir: &Path) -> BTreeSet<u16> {
    let mut ports = BTreeSet::new();
    for (file, state) in [("tcp", "0A"), ("tcp6", "0A"), ("udp", "07"), ("udp6", "07")] {
        if let Ok(text) = std::fs::read_to_string(net_dir.join(file)) {
            parse_into(&text, state, &mut ports);
        }
    }
    ports
}

fn parse_into(text: &str, state: &str, ports: &mut BTreeSet<u16>) {
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.get(3) != Some(&state) {
            continue;
        }
        if let Some(port) = cols
            .get(1)
            .and_then(|l| l.rsplit(':').next())
            .and_then(|h| u16::from_str_radix(h, 16).ok())
        {
            ports.insert(port);
        }
    }
}

/// Lauschende Ports im Netz-Namespace `netns` (z. B. `/run/netns/nexo-…`). Gelesen wird in
/// einem eigenen, kurzlebigen Thread, der in den Namespace wechselt – der Rest des Daemons
/// bleibt im Host-Netz.
pub fn ports_in_netns(netns: &str) -> Result<BTreeSet<u16>> {
    let ns = std::fs::File::open(netns).with_context(|| format!("{netns} öffnen"))?;
    std::thread::spawn(move || -> Result<BTreeSet<u16>> {
        if unsafe { libc::setns(ns.as_raw_fd(), libc::CLONE_NEWNET) } != 0 {
            return Err(std::io::Error::last_os_error()).context("Netz-Namespace wechseln");
        }
        // /proc/thread-self/net zeigt das Netz des aufrufenden Threads (nicht des Prozesses).
        Ok(listening_ports(Path::new("/proc/thread-self/net")))
    })
    .join()
    .map_err(|_| anyhow::anyhow!("Port-Prüfung abgestürzt"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_net() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000:6989 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:1F90 0100007F:9C40 01 00000000:00000000 00:00000000 00000000  1000        0 2 1 0000000000000000 20 4 30 10 -1\n";
        let udp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops\n  10: 00000000:0A2E 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 3 2 0000000000000000 0\n";
        let mut p = BTreeSet::new();
        parse_into(tcp, "0A", &mut p);
        parse_into(udp, "07", &mut p);
        // 0x6989 = 27017 (LISTEN), 0x1F90 = 8080 nur verbunden → zählt nicht, 0x0A2E = 2606 UDP
        assert_eq!(p.into_iter().collect::<Vec<_>>(), vec![2606, 27017]);
    }

    #[test]
    fn sees_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(listening_ports(Path::new("/proc/self/net")).contains(&port));
        // Eigener Namespace des Prozesses (wie ein Container-Netz, nur ohne Wechsel). Der Wechsel des
        // Namespace braucht root – ohne (z. B. im GitHub-Build) wird dieser Teil übersprungen.
        match ports_in_netns("/proc/self/ns/net") {
            Ok(ports) => assert!(ports.contains(&port)),
            Err(e) if unsafe { libc::geteuid() } != 0 => eprintln!("übersprungen (kein root): {e}"),
            Err(e) => panic!("{e}"),
        }
    }
}
