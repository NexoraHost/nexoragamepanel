//! Netzwerk-Isolation der Gameserver.
//!
//! Modus `bridge` (Standard): Jeder Container bekommt einen eigenen Netzwerk-Namespace
//! mit eigener IP an der Bridge `nexo0`. Spieler-Traffic wird per nftables-DNAT direkt im
//! Kernel weitergeleitet (kein Userland-Proxy, keine Zusatzlatenz). Server können sich
//! nicht gegenseitig erreichen (isolierte Bridge-Ports) und keine Dienste des Nodes
//! (SSH, Daemon-API, Datenbanken auf dem Host) ansprechen.
//!
//! Modus `host`: Container teilen das Host-Netz (minimal schneller, aber ohne
//! Isolation – nur für eigene, vertrauenswürdige Server).

use crate::config::NetworkMode;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tokio::{io::AsyncWriteExt, process::Command};

pub const BRIDGE: &str = "nexo0";
/// Port der Node-eigenen MariaDB (siehe `database.rs`).
const DB_PORT: u16 = 3306;
/// Internes IPv6-Netz der Gameserver (ULA, nicht aus dem Internet routbar; nach außen per NAT).
const ULA_PREFIX: &str = "fd4e:6578:6f00";

fn ula_gateway() -> Ipv6Addr {
    format!("{ULA_PREFIX}::1").parse().unwrap()
}

/// IPv6-Adresse eines Containers, abgeleitet aus seiner IPv4 (10.88.x.y → fd4e:6578:6f00::x:y).
fn ula_for(ip: Ipv4Addr) -> Ipv6Addr {
    let o = ip.octets();
    let host = (u16::from(o[2]) << 8) | u16::from(o[3]);
    format!("{ULA_PREFIX}::{host:x}").parse().unwrap()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct NetSettings {
    ipv6: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Lease {
    pub ip: Ipv4Addr,
    pub netns: String,
    /// Öffentliche IP der Zuweisung (`0.0.0.0` = alle lokalen Adressen).
    pub host_ip: String,
    pub ports: Vec<u16>,
    /// IPv6-Adresse im Container (nur wenn IPv6 beim Start aktiv war).
    #[serde(default)]
    pub ip6: Option<Ipv6Addr>,
}

pub struct Network {
    mode: NetworkMode,
    prefix: [u8; 2],
    leases: Mutex<HashMap<String, Lease>>,
    /// nft-Läufe nacheinander (sonst kann ein älterer Stand einen neueren überschreiben).
    apply_lock: tokio::sync::Mutex<()>,
    /// Ausnahmen von der Sperre interner Netze (`NODE_NET_ALLOW`, z. B. eine Datenbank des Hosters).
    allow_private: Vec<String>,
    /// IPv6 für Gameserver (im Panel pro Node schaltbar, gespeichert in `network.json`).
    ipv6: AtomicBool,
    settings_path: PathBuf,
    /// MariaDB des Nodes (vom Installer eingerichtet, `mariadb.json`): Gameserver dürfen
    /// den Host dann auf Port 3306 erreichen – sonst bleibt der Host für sie komplett zu.
    database: AtomicBool,
    database_path: PathBuf,
}

/// Interne/private Netze, die Gameserver nicht erreichen dürfen (Panel-Backend, andere Nodes,
/// Datenbanken, Hypervisor-Management, Docker-Container …).
/// Neue ausgehende Verbindungen je Gameserver (Burst für Mod-/Update-Downloads). Spiele bauen
/// nur wenige Verbindungen auf; Portscans, Flood-Angriffe auf viele Ziele oder Proxy-/Botnetz-
/// Missbrauch brauchen tausende pro Sekunde und laufen hier ins Leere.
const NEW_FLOWS: &str = "100/second burst 400 packets";

const PRIVATE_V4: &str = "10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10, 169.254.0.0/16, 192.0.0.0/24, 198.18.0.0/15, 224.0.0.0/4, 240.0.0.0/4";

fn set_sysctl(path: &str, value: &str) {
    if let Err(e) = std::fs::write(path, value) {
        tracing::debug!("{path}: {e}");
    }
}

async fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .await
        .with_context(|| format!("{cmd} ausführen"))?;
    if !out.status.success() {
        bail!(
            "{cmd} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Mehrere `ip`-Befehle in EINEM Prozess (`ip -batch -`), optional im Namespace `netns`.
/// Spart pro Serverstart mehrere Prozessstarts.
async fn ip_batch(netns: Option<&str>, lines: &[String], force: bool) -> Result<()> {
    let mut cmd = Command::new("ip");
    if force {
        cmd.arg("-force");
    }
    if let Some(ns) = netns {
        cmd.args(["-n", ns]);
    }
    let mut child = cmd
        .args(["-batch", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("ip starten")?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(lines.join("\n").as_bytes())
        .await?;
    let out = child.wait_with_output().await?;
    if !out.status.success() && !force {
        bail!("ip: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

async fn ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn parse_subnet(subnet: &str) -> Result<[u8; 2]> {
    let (addr, len) = subnet
        .split_once('/')
        .ok_or_else(|| anyhow!("Subnetz ohne Präfix: {subnet}"))?;
    if len != "16" {
        bail!("NODE_BRIDGE_SUBNET muss ein /16 sein");
    }
    let ip: Ipv4Addr = addr.parse()?;
    let o = ip.octets();
    Ok([o[0], o[1]])
}

/// Kurzer, eindeutiger Name für das Host-Ende des veth-Paars (max. 15 Zeichen).
pub fn veth_name(container_id: &str) -> String {
    format!(
        "nx{}",
        &hex::encode(Sha256::digest(container_id.as_bytes()))[..12]
    )
}

/// Netzwerk-Traffic eines Containers seit dem Start (Bytes) aus Sicht des Gameservers:
/// (eingehend, ausgehend). Liest die Zähler des Host-Endes vom veth-Paar – kostet nur zwei
/// kleine sysfs-Lesezugriffe, keine Paketzählung in nftables. `None` im Host-Netz-Modus.
pub fn traffic(container_id: &str) -> Option<(u64, u64)> {
    let dir = format!("/sys/class/net/{}/statistics", veth_name(container_id));
    let num = |f: &str| {
        std::fs::read_to_string(format!("{dir}/{f}"))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    };
    // Host-Seite: tx = zum Container hin (eingehend), rx = vom Container (ausgehend).
    Some((num("tx_bytes")?, num("rx_bytes")?))
}

impl Network {
    pub async fn init(
        mode: NetworkMode,
        subnet: &str,
        data_root: &std::path::Path,
    ) -> Result<Self> {
        let settings_path = data_root.join("network.json");
        let ipv6_default = matches!(
            nexo_common::env_or("NODE_IPV6", "off").as_str(),
            "on" | "true" | "1"
        );
        let settings: NetSettings = std::fs::read(&settings_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(NetSettings { ipv6: ipv6_default });
        let allow_private = nexo_common::env_or("NODE_NET_ALLOW", "")
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| {
                let (ip, bits) = c.split_once('/').unwrap_or((c, "32"));
                match (ip.parse::<Ipv4Addr>(), bits.parse::<u8>()) {
                    (Ok(ip), Ok(b)) if b <= 32 => Ok(format!("{ip}/{b}")),
                    _ => Err(anyhow::anyhow!("NODE_NET_ALLOW: ungültiges Netz {c:?}")),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let net = Self {
            mode,
            prefix: parse_subnet(subnet)?,
            leases: Mutex::new(HashMap::new()),
            apply_lock: Default::default(),
            allow_private,
            ipv6: AtomicBool::new(settings.ipv6),
            settings_path,
            database: AtomicBool::new(data_root.join(crate::database::CONFIG_FILE).exists()),
            database_path: data_root.join(crate::database::CONFIG_FILE),
        };
        if mode == NetworkMode::Host {
            tracing::warn!("Netzwerkmodus 'host': Gameserver sind NICHT netzwerkisoliert");
            return Ok(net);
        }
        if !ok("ip", &["link", "show", BRIDGE]).await {
            run("ip", &["link", "add", BRIDGE, "type", "bridge"]).await?;
        }
        let gw = format!("{}/16", net.gateway());
        let _ = run("ip", &["addr", "add", &gw, "dev", BRIDGE]).await; // existiert ggf. schon
        run("ip", &["link", "set", BRIDGE, "up"]).await?;
        std::fs::write("/proc/sys/net/ipv4/ip_forward", "1").context("IP-Forwarding aktivieren")?;
        net.host_ipv6(settings.ipv6).await;
        net.docker_compat().await;
        net.apply_rules().await?;
        Ok(net)
    }

    pub fn mode(&self) -> NetworkMode {
        self.mode
    }

    pub fn ipv6_enabled(&self) -> bool {
        self.mode == NetworkMode::Bridge && self.ipv6.load(Ordering::Relaxed)
    }

    /// IPv6 an/aus (aus dem Panel). Firewall sofort; Gameserver bekommen IPv6 beim nächsten Start.
    pub async fn set_ipv6(&self, on: bool) -> Result<()> {
        if self.mode == NetworkMode::Host {
            bail!("Im Netzwerkmodus 'host' nicht verfügbar");
        }
        std::fs::write(
            &self.settings_path,
            serde_json::to_vec(&NetSettings { ipv6: on })?,
        )?;
        self.ipv6.store(on, Ordering::Relaxed);
        self.host_ipv6(on).await;
        self.apply_rules().await
    }

    /// Nach dem Einrichten der MariaDB: Port 3306 für Gameserver freigeben (nur bei Änderung).
    pub async fn refresh_database(&self) -> Result<()> {
        let on = self.database_path.exists();
        if self.database.swap(on, Ordering::Relaxed) != on {
            tracing::info!(
                "Datenbank-Port 3306 für Gameserver {}",
                if on { "freigegeben" } else { "gesperrt" }
            );
            self.apply_rules().await?;
        }
        Ok(())
    }

    /// IPv6 auf der Bridge (und Weiterleitung im Host) ein- bzw. ausschalten.
    async fn host_ipv6(&self, on: bool) {
        set_sysctl(&format!("/proc/sys/net/ipv6/conf/{BRIDGE}/accept_ra"), "0");
        if !on {
            // Ohne IPv6 auf der Bridge erreichen Container den Host auch nicht über Link-Local.
            set_sysctl(
                &format!("/proc/sys/net/ipv6/conf/{BRIDGE}/disable_ipv6"),
                "1",
            );
            return;
        }
        set_sysctl(
            &format!("/proc/sys/net/ipv6/conf/{BRIDGE}/disable_ipv6"),
            "0",
        );
        let _ = run(
            "ip",
            &[
                "-6",
                "addr",
                "add",
                &format!("{}/64", ula_gateway()),
                "dev",
                BRIDGE,
                "nodad",
            ],
        )
        .await;
        // Wichtig: Mit eingeschalteter Weiterleitung ignoriert Linux Router-Advertisements – Hosts,
        // die ihre IPv6 per SLAAC bekommen, würden sonst ihre eigene IPv6-Verbindung verlieren.
        // accept_ra=2 heißt „trotzdem annehmen“.
        if let Ok(entries) = std::fs::read_dir("/proc/sys/net/ipv6/conf") {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if matches!(name.as_str(), "all" | "default" | "lo" | BRIDGE)
                    || name.starts_with("nx")
                {
                    continue;
                }
                let p = e.path().join("accept_ra");
                if std::fs::read_to_string(&p).is_ok_and(|v| v.trim() == "1") {
                    set_sysctl(&p.to_string_lossy(), "2");
                }
            }
        }
        set_sysctl("/proc/sys/net/ipv6/conf/all/forwarding", "1");
    }

    /// Globale IPv6-Adressen des Hosts (für die Anzeige im Panel).
    pub fn public_ipv6() -> Vec<String> {
        let Ok(raw) = std::fs::read_to_string("/proc/net/if_inet6") else {
            return vec![];
        };
        let mut out = Vec::new();
        for line in raw.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (Some(hex), Some(scope), Some(ifname)) = (f.first(), f.get(3), f.get(5)) else {
                continue;
            };
            if *scope != "00" || *ifname == BRIDGE || ifname.starts_with("nx") || hex.len() != 32 {
                continue;
            }
            let Ok(n) = u128::from_str_radix(hex, 16) else {
                continue;
            };
            let ip = Ipv6Addr::from(n);
            if (ip.segments()[0] & 0xfe00) == 0xfc00 {
                continue; // ULA
            }
            out.push(ip.to_string());
        }
        out
    }

    fn gateway(&self) -> Ipv4Addr {
        Ipv4Addr::new(self.prefix[0], self.prefix[1], 0, 1)
    }

    /// MySQL-Host-Muster des internen Netzes (Gameserver dieses Nodes), z. B. `10.88.0.0/255.255.0.0`.
    /// Von dort dürfen Kunden-Konten ohne TLS verbinden (der Verkehr verlässt den Server nie).
    /// Im Host-Netz-Modus gibt es kein eigenes Netz → `None` (dann überall TLS).
    pub fn mysql_internal_host(&self) -> Option<String> {
        (self.mode == NetworkMode::Bridge)
            .then(|| format!("{}.{}.0.0/255.255.0.0", self.prefix[0], self.prefix[1]))
    }

    fn subnet(&self) -> String {
        format!("{}.{}.0.0/16", self.prefix[0], self.prefix[1])
    }

    /// Docker setzt die FORWARD-Policy auf DROP; über DOCKER-USER wird unsere Bridge freigegeben.
    /// Wichtig für Nodes, die von Pterodactyl/Wings umziehen und Docker (oder Reste davon) haben.
    /// Läuft direkt über nftables (auch ohne `iptables`-Programm). Unsere eigene Kette prüft
    /// vorher (höhere Priorität) – hier wird nur noch durchgelassen, was sie erlaubt hat.
    async fn docker_compat(&self) {
        let Ok(out) = Command::new("nft")
            .args(["list", "chain", "ip", "filter", "DOCKER-USER"])
            .output()
            .await
        else {
            return;
        };
        if !out.status.success() {
            return; // kein Docker (bzw. kein iptables-nft)
        }
        let chain = String::from_utf8_lossy(&out.stdout);
        let rules = [
            format!("iifname \"{BRIDGE}\" accept"),
            format!("oifname \"{BRIDGE}\" ct state established,related accept"),
            format!("oifname \"{BRIDGE}\" ct status dnat accept"),
        ];
        for rule in rules.iter().rev() {
            if chain.contains(rule.as_str()) {
                continue;
            }
            let args: Vec<&str> = ["insert", "rule", "ip", "filter", "DOCKER-USER"]
                .into_iter()
                .chain(rule.split(' '))
                .collect();
            match run("nft", &args).await {
                Ok(()) => {
                    tracing::info!("Docker erkannt: {BRIDGE} in DOCKER-USER freigegeben ({rule})")
                }
                Err(e) => tracing::warn!("Docker-Kompatibilität: {e:#}"),
            }
        }
    }

    fn allocate_ip(&self, leases: &HashMap<String, Lease>) -> Result<Ipv4Addr> {
        let used: std::collections::HashSet<Ipv4Addr> = leases.values().map(|l| l.ip).collect();
        for n in 2u32..65534 {
            let ip = Ipv4Addr::new(
                self.prefix[0],
                self.prefix[1],
                (n >> 8) as u8,
                (n & 0xff) as u8,
            );
            if !used.contains(&ip) {
                return Ok(ip);
            }
        }
        bail!("keine freie IP im Server-Netz")
    }

    /// Legt den Netzwerk-Namespace eines Containers an. `None` im Host-Modus.
    pub async fn setup(
        &self,
        container_id: &str,
        host_ip: &str,
        ports: Vec<u16>,
    ) -> Result<Option<Lease>> {
        if self.mode == NetworkMode::Host {
            return Ok(None);
        }
        // Landet im nft-Skript – nur echte IPv4-Adressen zulassen.
        if !host_ip.is_empty() && host_ip.parse::<Ipv4Addr>().is_err() {
            bail!("ungültige Server-IP {host_ip:?}");
        }
        let netns = format!("nx-{container_id}");
        let veth = veth_name(container_id);
        // Reste eines früheren Laufs entfernen (Fehler egal: meist gibt es nichts).
        let _ = ip_batch(
            None,
            &[format!("netns del {netns}"), format!("link del {veth}")],
            true,
        )
        .await;

        let lease = {
            let mut leases = self.leases.lock().unwrap();
            // Nie zwei Server auf demselben Port: sonst bekommt nur einer die Spieler, der andere
            // ist unerreichbar (z. B. Rest eines Umzugs oder doppelt eingetragene Ports).
            if let Some(port) = port_conflict(&leases, container_id, host_ip, &ports) {
                bail!("Port {port} wird auf diesem Node schon von einem anderen laufenden Server benutzt");
            }
            let ip = self.allocate_ip(&leases)?;
            let ip6 = self.ipv6_enabled().then(|| ula_for(ip));
            let lease = Lease {
                ip,
                netns: netns.clone(),
                host_ip: host_ip.to_string(),
                ports,
                ip6,
            };
            leases.insert(container_id.to_string(), lease.clone());
            lease
        };
        let result = async {
            let addr = format!("{}/16", lease.ip);
            let gw = self.gateway().to_string();
            ip_batch(
                None,
                &[
                    format!("netns add {netns}"),
                    format!("link add {veth} type veth peer name eth0 netns {netns}"),
                ],
                false,
            )
            .await?;
            set_sysctl(
                &format!("/proc/sys/net/ipv6/conf/{veth}/disable_ipv6"),
                if lease.ip6.is_some() { "0" } else { "1" },
            );
            set_sysctl(&format!("/proc/sys/net/ipv6/conf/{veth}/accept_ra"), "0");
            ip_batch(
                None,
                &[format!("link set {veth} master {BRIDGE} up")],
                false,
            )
            .await?;
            run(
                "bridge",
                &[
                    "link", "set", "dev", &veth, "isolated", "on", "learning", "off",
                ],
            )
            .await?;
            let mut inner = vec![
                format!("addr add {addr} dev eth0"),
                "link set eth0 up".to_string(),
                "link set lo up".to_string(),
                format!("route add default via {gw}"),
            ];
            if let Some(ip6) = lease.ip6 {
                inner.push(format!("addr add {ip6}/64 dev eth0 nodad"));
                inner.push(format!("route add default via {}", ula_gateway()));
            }
            ip_batch(Some(&netns), &inner, false).await?;
            self.apply_rules().await
        }
        .await;
        if let Err(e) = result {
            self.teardown(container_id).await;
            return Err(e);
        }
        Ok(Some(lease))
    }

    /// Übernimmt eine bestehende Zuweisung (nach Daemon-Neustart). Die Regeln werden danach
    /// einmal für alle mit `apply_rules` geschrieben (nicht pro Server).
    pub fn restore(&self, container_id: &str, lease: Lease) {
        self.leases
            .lock()
            .unwrap()
            .insert(container_id.to_string(), lease);
    }

    /// Netz-Zuweisung eines laufenden Containers (IP im Gameserver-Netz).
    pub fn lease(&self, container_id: &str) -> Option<Lease> {
        self.leases.lock().unwrap().get(container_id).cloned()
    }

    pub async fn teardown(&self, container_id: &str) {
        if self.mode == NetworkMode::Host {
            return;
        }
        let removed = self.leases.lock().unwrap().remove(container_id);
        let netns = removed
            .map(|l| l.netns)
            .unwrap_or_else(|| format!("nx-{container_id}"));
        let _ = ip_batch(
            None,
            &[
                format!("netns del {netns}"),
                format!("link del {}", veth_name(container_id)),
            ],
            true,
        )
        .await;
        if let Err(e) = self.apply_rules().await {
            tracing::error!("nftables-Regeln aktualisieren: {e:#}");
        }
    }

    pub async fn apply_rules(&self) -> Result<()> {
        if self.mode == NetworkMode::Host {
            return Ok(());
        }
        let _guard = self.apply_lock.lock().await;
        let dns: Vec<String> = resolv_conf()
            .lines()
            .filter_map(|l| l.strip_prefix("nameserver "))
            .filter(|ip| ip.parse::<Ipv4Addr>().is_ok())
            .map(str::to_string)
            .collect();
        let script = {
            let leases = self.leases.lock().unwrap();
            let mut list: Vec<&Lease> = leases.values().collect();
            list.sort_by_key(|l| l.ip);
            render_rules(
                &self.subnet(),
                self.gateway(),
                &list,
                &dns,
                &self.allow_private,
                self.ipv6_enabled(),
                self.database.load(Ordering::Relaxed),
            )
        };
        let mut child = Command::new("nft")
            .args(["-f", "-"])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("nft starten")?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .await?;
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            bail!("nft: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        self.docker_compat().await;
        Ok(())
    }
}

/// Ist `0.0.0.0` (oder leer) – gilt dann für alle Adressen des Nodes.
fn any_ip(ip: &str) -> bool {
    ip.is_empty() || ip == "0.0.0.0"
}

/// Erster Port aus `ports`, den schon ein anderer Container auf derselben (oder jeder) Adresse
/// weitergeleitet bekommt.
fn port_conflict(leases: &HashMap<String, Lease>, me: &str, host_ip: &str, ports: &[u16]) -> Option<u16> {
    leases
        .iter()
        .filter(|(id, l)| id.as_str() != me && (any_ip(host_ip) || any_ip(&l.host_ip) || l.host_ip == host_ip))
        .find_map(|(_, l)| ports.iter().copied().find(|p| l.ports.contains(p)))
}

/// Erzeugt die komplette nftables-Tabelle (wird atomar ersetzt).
fn render_rules(
    subnet: &str,
    gateway: Ipv4Addr,
    leases: &[&Lease],
    dns: &[String],
    allow: &[String],
    ipv6: bool,
    database: bool,
) -> String {
    let mut dnat = String::new();
    let mut dnat_local = String::new();
    for l in leases.iter().filter(|l| !l.ports.is_empty()) {
        let ports = l
            .ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let matcher = if l.host_ip == "0.0.0.0" || l.host_ip.is_empty() {
            "fib daddr type local".to_string()
        } else {
            format!("ip daddr {}", l.host_ip)
        };
        dnat.push_str(&format!(
            "        {matcher} meta l4proto {{ tcp, udp }} th dport {{ {ports} }} dnat to {}\n",
            l.ip
        ));
        dnat_local.push_str(&format!(
            "        ip daddr != 127.0.0.0/8 {matcher} meta l4proto {{ tcp, udp }} th dport {{ {ports} }} dnat to {}\n",
            l.ip
        ));
    }
    // DNS-Server des Hosts (oft im internen Netz) und erlaubte Ausnahmen vor der Sperre.
    let mut exceptions = String::new();
    if !dns.is_empty() {
        exceptions.push_str(&format!("        iifname \"{BRIDGE}\" ip daddr {{ {} }} meta l4proto {{ tcp, udp }} th dport 53 accept\n", dns.join(", ")));
    }
    if !allow.is_empty() {
        exceptions.push_str(&format!(
            "        iifname \"{BRIDGE}\" ip daddr {{ {} }} accept\n",
            allow.join(", ")
        ));
    }
    // Nur Gameserver: kein Mailversand an fremde Mailserver (Spam) und keine Massen-Verbindungen.
    let abuse_v4 = format!(
        "        iifname \"{BRIDGE}\" tcp dport 25 drop\n        iifname \"{BRIDGE}\" ct state new update @flood {{ ip saddr limit rate over {NEW_FLOWS} }} drop\n"
    );
    let table6 = render_rules6(leases, ipv6, database);
    // MariaDB des Nodes: nur dieser eine Port des Hosts ist für Gameserver erreichbar.
    let db_input = if database {
        format!("        iifname \"{BRIDGE}\" tcp dport {DB_PORT} accept\n")
    } else {
        String::new()
    };
    format!(
        r#"table ip nexoforge
delete table ip nexoforge
table ip6 nexoforge6
delete table ip6 nexoforge6
{table6}table ip nexoforge {{
    set flood {{ type ipv4_addr; flags dynamic; timeout 60s; size 65535; }}
    chain prerouting {{
        type nat hook prerouting priority dstnat - 5; policy accept;
{dnat}    }}
    chain output {{
        type nat hook output priority -105; policy accept;
{dnat_local}    }}
    chain postrouting {{
        type nat hook postrouting priority srcnat - 5; policy accept;
        ip saddr {subnet} oifname != "{BRIDGE}" masquerade
        ip saddr {subnet} oifname "{BRIDGE}" ct status dnat masquerade
    }}
    chain forward {{
        type filter hook forward priority filter - 5; policy accept;
        ct state established,related accept
        oifname "{BRIDGE}" ct status dnat accept
        oifname "{BRIDGE}" drop
        iifname "{BRIDGE}" ip saddr != {subnet} drop
        iifname "{BRIDGE}" ip daddr 169.254.0.0/16 drop
        iifname "{BRIDGE}" oifname "{BRIDGE}" ct status dnat accept
        iifname "{BRIDGE}" oifname "{BRIDGE}" drop
{exceptions}        iifname "{BRIDGE}" ip daddr {{ {PRIVATE_V4} }} drop
{abuse_v4}    }}
    chain input {{
        type filter hook input priority filter - 5; policy accept;
        iifname "{BRIDGE}" ct state established,related accept
        iifname "{BRIDGE}" ip daddr {gateway} icmp type echo-request accept
{db_input}        iifname "{BRIDGE}" drop
    }}
}}
"#
    )
}

/// IPv6-Tabelle: aus = alles aus dem Gameserver-Netz verwerfen; an = Portweiterleitung von den
/// IPv6-Adressen des Hosts zu den Containern (nur für Zuweisungen auf „alle Adressen“), NAT nach
/// außen und dieselbe Isolation wie bei IPv4 (keine anderen Server, kein Host, keine internen Netze).
fn render_rules6(leases: &[&Lease], ipv6: bool, database: bool) -> String {
    if !ipv6 {
        return format!(
            r#"table ip6 nexoforge6 {{
    chain input {{
        type filter hook input priority filter - 5; policy accept;
        iifname "{BRIDGE}" drop
    }}
    chain forward {{
        type filter hook forward priority filter - 5; policy accept;
        iifname "{BRIDGE}" drop
        oifname "{BRIDGE}" drop
    }}
}}
"#
        );
    }
    let db_input = if database {
        format!("        iifname \"{BRIDGE}\" tcp dport {DB_PORT} accept\n")
    } else {
        String::new()
    };
    let ula = format!("{ULA_PREFIX}::/64");
    let gw = ula_gateway();
    let (mut dnat, mut dnat_local) = (String::new(), String::new());
    for l in leases
        .iter()
        .filter(|l| !l.ports.is_empty() && (l.host_ip == "0.0.0.0" || l.host_ip.is_empty()))
    {
        let Some(ip6) = l.ip6 else { continue };
        let ports = l
            .ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        dnat.push_str(&format!("        fib daddr type local meta l4proto {{ tcp, udp }} th dport {{ {ports} }} dnat to {ip6}\n"));
        dnat_local.push_str(&format!("        ip6 daddr != ::1 fib daddr type local meta l4proto {{ tcp, udp }} th dport {{ {ports} }} dnat to {ip6}\n"));
    }
    format!(
        r#"table ip6 nexoforge6 {{
    set flood {{ type ipv6_addr; flags dynamic; timeout 60s; size 65535; }}
    chain prerouting {{
        type nat hook prerouting priority dstnat - 5; policy accept;
{dnat}    }}
    chain output {{
        type nat hook output priority -105; policy accept;
{dnat_local}    }}
    chain postrouting {{
        type nat hook postrouting priority srcnat - 5; policy accept;
        ip6 saddr {ula} oifname != "{BRIDGE}" masquerade
        ip6 saddr {ula} oifname "{BRIDGE}" ct status dnat masquerade
    }}
    chain forward {{
        type filter hook forward priority filter - 5; policy accept;
        ct state established,related accept
        iifname "{BRIDGE}" ip6 saddr != {ula} drop
        iifname "{BRIDGE}" oifname "{BRIDGE}" ct status dnat accept
        iifname "{BRIDGE}" oifname "{BRIDGE}" drop
        iifname "{BRIDGE}" ip6 daddr {{ fc00::/7, fe80::/10, ff00::/8, ::ffff:0:0/96, 64:ff9b::/96, 2002::/16, 2001:db8::/32, 100::/64 }} drop
        iifname "{BRIDGE}" tcp dport 25 drop
        iifname "{BRIDGE}" ct state new update @flood {{ ip6 saddr limit rate over {NEW_FLOWS} }} drop
        oifname "{BRIDGE}" ct status dnat accept
        oifname "{BRIDGE}" drop
    }}
    chain input {{
        type filter hook input priority filter - 5; policy accept;
        iifname "{BRIDGE}" ct state established,related accept
        iifname "{BRIDGE}" icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert }} accept
        iifname "{BRIDGE}" ip6 daddr {gw} icmpv6 type echo-request accept
{db_input}        iifname "{BRIDGE}" drop
    }}
}}
"#
    )
}

/// DNS-Server für Container: die des Hosts, ohne Loopback-Adressen (im eigenen
/// Netzwerk-Namespace nicht erreichbar), sonst öffentliche Resolver.
pub fn resolv_conf() -> String {
    let mut servers: Vec<String> = Vec::new();
    for path in ["/etc/resolv.conf", "/run/systemd/resolve/resolv.conf"] {
        if let Ok(content) = std::fs::read_to_string(path) {
            for line in content.lines() {
                if let Some(ns) = line.trim().strip_prefix("nameserver") {
                    let ns = ns.trim();
                    let loopback = ns
                        .parse::<std::net::IpAddr>()
                        .map(|ip| ip.is_loopback())
                        .unwrap_or(true);
                    if !loopback && !servers.iter().any(|s| s == ns) {
                        servers.push(ns.to_string());
                    }
                }
            }
        }
        if !servers.is_empty() {
            break;
        }
    }
    if servers.is_empty() {
        servers = vec!["1.1.1.1".into(), "9.9.9.9".into()];
    }
    servers
        .iter()
        .take(3)
        .map(|s| format!("nameserver {s}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn veth_names_fit_kernel_limit() {
        assert!(veth_name("a0000000000040008000000000000001-install").len() <= 15);
        assert_ne!(veth_name("a"), veth_name("a-install"));
    }

    #[test]
    fn finds_port_conflicts() {
        let lease = |host_ip: &str, ports: Vec<u16>| Lease {
            ip: "10.88.0.2".parse().unwrap(),
            netns: "nx".into(),
            host_ip: host_ip.into(),
            ports,
            ip6: None,
        };
        let mut l = HashMap::new();
        l.insert("a".to_string(), lease("0.0.0.0", vec![25565, 25566]));
        l.insert("b".to_string(), lease("94.0.0.5", vec![27015]));
        // Gleicher Port auf „alle Adressen“ bzw. derselben Adresse: Konflikt.
        assert_eq!(port_conflict(&l, "c", "0.0.0.0", &[25566]), Some(25566));
        assert_eq!(port_conflict(&l, "c", "94.0.0.5", &[25565]), Some(25565));
        assert_eq!(port_conflict(&l, "c", "0.0.0.0", &[27015]), Some(27015));
        assert_eq!(port_conflict(&l, "c", "94.0.0.5", &[27015]), Some(27015));
        // Andere Adresse, freier Port oder der eigene (Neustart): kein Konflikt.
        assert_eq!(port_conflict(&l, "c", "94.0.0.6", &[27015]), None);
        assert_eq!(port_conflict(&l, "c", "0.0.0.0", &[25570]), None);
        assert_eq!(port_conflict(&l, "a", "0.0.0.0", &[25565]), None);
    }

    #[test]
    fn renders_dnat_rules() {
        let a = Lease {
            ip: "10.88.0.2".parse().unwrap(),
            netns: "nx-a".into(),
            host_ip: "0.0.0.0".into(),
            ports: vec![25565, 25575],
            ip6: Some(ula_for("10.88.0.2".parse().unwrap())),
        };
        let b = Lease {
            ip: "10.88.0.3".parse().unwrap(),
            netns: "nx-b".into(),
            host_ip: "94.0.0.5".into(),
            ports: vec![27015],
            ip6: Some(ula_for("10.88.0.3".parse().unwrap())),
        };
        let installer = Lease {
            ip: "10.88.0.4".parse().unwrap(),
            netns: "nx-c".into(),
            host_ip: "0.0.0.0".into(),
            ports: vec![],
            ip6: None,
        };
        let r = render_rules(
            "10.88.0.0/16",
            "10.88.0.1".parse().unwrap(),
            &[&a, &b, &installer],
            &["192.168.1.1".into()],
            &[],
            false,
            false,
        );
        assert!(r.contains("fib daddr type local meta l4proto { tcp, udp } th dport { 25565, 25575 } dnat to 10.88.0.2"));
        assert!(r.contains(
            "ip daddr 94.0.0.5 meta l4proto { tcp, udp } th dport { 27015 } dnat to 10.88.0.3"
        ));
        assert!(!r.contains("10.88.0.4"));
        assert!(r.contains(r#"iifname "nexo0" drop"#));
        assert!(r.contains("table ip6 nexoforge6"));
        assert!(r.contains("ip daddr { 192.168.1.1 } meta l4proto { tcp, udp } th dport 53 accept"));
        let dns_pos = r.find("th dport 53 accept").unwrap();
        assert!(
            dns_pos < r.find("10.0.0.0/8, 172.16.0.0/12").unwrap(),
            "DNS-Ausnahme muss vor der Sperre stehen"
        );
        assert!(
            !r.contains("fd4e:6578:6f00"),
            "IPv6 aus: keine IPv6-Weiterleitung"
        );
        let r6 = render_rules(
            "10.88.0.0/16",
            "10.88.0.1".parse().unwrap(),
            &[&a, &b, &installer],
            &[],
            &[],
            true,
            false,
        );
        assert!(r6.contains("th dport { 25565, 25575 } dnat to fd4e:6578:6f00::2"));
        assert!(
            !r6.contains("dnat to fd4e:6578:6f00::3"),
            "IP-gebundene Zuweisung nur über IPv4"
        );
        assert!(
            r6.contains("fe80::/10")
                && r6.contains("ip6 saddr fd4e:6578:6f00::/64 oifname != \"nexo0\" masquerade")
        );
        assert_eq!(
            ula_for("10.88.1.5".parse().unwrap()).to_string(),
            "fd4e:6578:6f00::105"
        );
        // Nur Gameserver: kein SMTP, Verbindungs-Limit pro Server (v4 und v6), DNS-Ausnahme davor.
        for rules in [&r, &r6] {
            assert!(rules.contains(r#"iifname "nexo0" tcp dport 25 drop"#));
            assert!(
                rules.contains("ct state new update @flood { ip saddr limit rate over 100/second")
            );
            assert!(dns_pos < r.find("update @flood").unwrap());
        }
        assert!(r6.contains("update @flood { ip6 saddr limit rate over"));
        assert!(!r.contains("dport 3306"), "ohne MariaDB bleibt der Host zu");
        let rdb = render_rules(
            "10.88.0.0/16",
            "10.88.0.1".parse().unwrap(),
            &[&a],
            &[],
            &[],
            true,
            true,
        );
        let p = rdb.find("tcp dport 3306 accept").expect("3306 frei");
        assert!(
            p < rdb[p..]
                .find(r#"iifname "nexo0" drop"#)
                .map(|x| x + p)
                .unwrap()
        );
        assert_eq!(rdb.matches("tcp dport 3306 accept").count(), 2, "v4 und v6");
    }

    #[test]
    fn subnet_must_be_slash16() {
        assert_eq!(parse_subnet("10.88.0.0/16").unwrap(), [10, 88]);
        assert!(parse_subnet("10.88.0.0/24").is_err());
    }
}
