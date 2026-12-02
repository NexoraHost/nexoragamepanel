//! Schlafmodus: Ist niemand online, wird der Server gestoppt und der Node lauscht selbst auf dem
//! Port. Verbindet sich jemand, startet der Server wieder.
//!
//! Spieler zählen: Minecraft (Server-List-Ping) oder Steam-Spiele (A2S_INFO). Klappt die Abfrage
//! nicht, schläft der Server nie ein (lieber wach als unerreichbar).

use crate::server::{Manager, PowerAction, Server, State};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SleepSpec {
    /// minecraft | a2s | tcp | udp
    pub protocol: String,
    /// Abfrage-Port (A2S), sonst der Hauptport.
    #[serde(default)]
    pub query_port: Option<u16>,
    /// Nach so vielen Minuten ohne Spieler einschlafen.
    pub minutes: u32,
}

impl SleepSpec {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.protocol.as_str(), "minecraft" | "a2s" | "tcp" | "udp")
            || !(5..=1440).contains(&self.minutes)
        {
            bail!("ungültige Schlafmodus-Einstellung");
        }
        Ok(())
    }
}

// ---------------- Minecraft (Java Edition) ----------------

fn write_varint(buf: &mut Vec<u8>, mut v: i32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v = ((v as u32) >> 7) as i32;
        if v != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if v == 0 {
            break;
        }
    }
}

async fn read_varint(s: &mut (impl AsyncReadExt + Unpin)) -> Result<i32> {
    let mut v: i32 = 0;
    for i in 0..5 {
        let b = s.read_u8().await?;
        v |= ((b & 0x7f) as i32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    bail!("VarInt zu lang")
}

fn varint_at(data: &[u8], pos: &mut usize) -> Result<i32> {
    let mut v: i32 = 0;
    for i in 0..5 {
        let b = *data.get(*pos).ok_or_else(|| anyhow!("zu kurz"))?;
        *pos += 1;
        v |= ((b & 0x7f) as i32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    bail!("VarInt zu lang")
}

fn packet(id: i32, body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::new();
    write_varint(&mut inner, id);
    inner.extend_from_slice(body);
    let mut out = Vec::new();
    write_varint(&mut out, inner.len() as i32);
    out.extend(inner);
    out
}

fn mc_string(s: &str) -> Vec<u8> {
    let mut b = Vec::new();
    write_varint(&mut b, s.len() as i32);
    b.extend_from_slice(s.as_bytes());
    b
}

async fn read_packet(s: &mut (impl AsyncReadExt + Unpin), max: usize) -> Result<Vec<u8>> {
    let len = read_varint(s).await?;
    if len <= 0 || len as usize > max {
        bail!("Paket ungültig");
    }
    let mut buf = vec![0u8; len as usize];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}

/// Spielerzahl per Server-List-Ping.
pub async fn minecraft_players(addr: SocketAddr) -> Result<u32> {
    let json = minecraft_status(addr).await?;
    json.pointer("/players/online")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .ok_or_else(|| anyhow!("keine Spielerzahl"))
}

/// Antwort des Server-List-Pings (Version, MOTD, Spieler inkl. Namensliste).
pub async fn minecraft_status(addr: SocketAddr) -> Result<serde_json::Value> {
    tokio::time::timeout(Duration::from_secs(4), async {
        let mut s = TcpStream::connect(addr).await?;
        let mut hs = Vec::new();
        write_varint(&mut hs, 767);
        hs.extend(mc_string(&addr.ip().to_string()));
        hs.extend(addr.port().to_be_bytes());
        write_varint(&mut hs, 1);
        s.write_all(&packet(0, &hs)).await?;
        s.write_all(&packet(0, &[])).await?;
        let p = read_packet(&mut s, 1 << 20).await?;
        let mut pos = 0;
        if varint_at(&p, &mut pos)? != 0 {
            bail!("unerwartete Antwort");
        }
        let len = varint_at(&p, &mut pos)? as usize;
        let json: serde_json::Value =
            serde_json::from_slice(p.get(pos..pos + len).ok_or_else(|| anyhow!("zu kurz"))?)?;
        Ok(json)
    })
    .await
    .map_err(|_| anyhow!("Zeitüberschreitung"))?
}

/// Spielerzahl per Steam-Abfrage (A2S_INFO, mit Challenge).
pub async fn a2s_players(addr: SocketAddr) -> Result<u32> {
    tokio::time::timeout(Duration::from_secs(4), async {
        let sock = UdpSocket::bind(if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        sock.connect(addr).await?;
        let mut req = b"\xFF\xFF\xFF\xFFTSource Engine Query\x00".to_vec();
        let mut buf = [0u8; 1400];
        for _ in 0..2 {
            sock.send(&req).await?;
            let n = sock.recv(&mut buf).await?;
            let d = &buf[..n];
            if d.len() >= 9 && d[4] == 0x41 {
                req.truncate(25);
                req.extend_from_slice(&d[5..9]);
                continue;
            }
            if d.len() < 6 || d[4] != 0x49 {
                bail!("unerwartete Antwort");
            }
            let mut pos = 6;
            for _ in 0..4 {
                let end = d[pos..]
                    .iter()
                    .position(|b| *b == 0)
                    .ok_or_else(|| anyhow!("zu kurz"))?;
                pos += end + 1;
            }
            pos += 2; // App-ID
            return d
                .get(pos)
                .map(|p| *p as u32)
                .ok_or_else(|| anyhow!("zu kurz"));
        }
        bail!("keine Antwort")
    })
    .await
    .map_err(|_| anyhow!("Zeitüberschreitung"))?
}

// ---------------- Wecken ----------------

const MOTD: &str = "§e💤 Server schläft §7– zum Aufwecken einfach verbinden";
const KICK: &str = "Der Server wird gestartet – bitte in etwa 30 Sekunden erneut verbinden.";

/// Eine Minecraft-Verbindung beantworten. `true` = jemand will spielen → aufwecken.
async fn handle_minecraft(mut s: TcpStream) -> Result<bool> {
    let hs = tokio::time::timeout(Duration::from_secs(5), read_packet(&mut s, 1024)).await??;
    let mut pos = 0;
    if varint_at(&hs, &mut pos)? != 0 {
        return Ok(false);
    }
    let protocol = varint_at(&hs, &mut pos)?;
    let host_len = varint_at(&hs, &mut pos)? as usize;
    pos += host_len + 2;
    let next = varint_at(&hs, &mut pos)?;
    match next {
        1 => {
            // Serverliste: Status beantworten, dann Ping/Pong.
            let _ = tokio::time::timeout(Duration::from_secs(5), read_packet(&mut s, 64)).await??;
            let status = serde_json::json!({
                "version": { "name": "💤", "protocol": protocol },
                "players": { "max": 0, "online": 0 },
                "description": { "text": MOTD },
            });
            s.write_all(&packet(0, &mc_string(&status.to_string())))
                .await?;
            if let Ok(Ok(p)) =
                tokio::time::timeout(Duration::from_secs(5), read_packet(&mut s, 64)).await
            {
                s.write_all(&{
                    let mut o = Vec::new();
                    write_varint(&mut o, p.len() as i32);
                    o.extend(p);
                    o
                })
                .await?;
            }
            Ok(false)
        }
        2 | 3 => {
            // Login: freundlich trennen und aufwecken.
            let msg = serde_json::json!({ "text": KICK, "color": "yellow" }).to_string();
            let _ = s.write_all(&packet(0, &mc_string(&msg))).await;
            let _ = s.flush().await;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Lauscht auf dem Port des schlafenden Servers, bis jemand spielen will.
async fn listen(protocol: &str, bind: SocketAddr, query: Option<SocketAddr>) -> Result<()> {
    match protocol {
        "minecraft" => {
            let l = TcpListener::bind(bind).await?;
            loop {
                let (s, _) = l.accept().await?;
                if let Ok(true) = handle_minecraft(s).await {
                    return Ok(());
                }
            }
        }
        "tcp" => {
            let l = TcpListener::bind(bind).await?;
            let _ = l.accept().await?;
            Ok(())
        }
        _ => {
            // UDP-Spiele: das erste Paket an Spiel- oder Abfrage-Port weckt den Server.
            let a = UdpSocket::bind(bind).await?;
            let mut buf = [0u8; 64];
            match query.filter(|q| *q != bind) {
                Some(q) => {
                    let b = UdpSocket::bind(q).await?;
                    let mut buf2 = [0u8; 64];
                    tokio::select! { r = a.recv_from(&mut buf) => { r?; } r = b.recv_from(&mut buf2) => { r?; } }
                }
                None => {
                    a.recv_from(&mut buf).await?;
                }
            }
            Ok(())
        }
    }
}

impl Manager {
    /// Adresse, unter der der Node den laufenden Gameserver selbst erreicht.
    pub(crate) async fn reach(&self, server: &Server, port: u16) -> Option<SocketAddr> {
        let (ip, cid) = server.with_spec(|s| (s.allocation.ip.clone(), s.id)).await;
        let _ = cid;
        if let Some(lease) = self.net_lease(&server.container_id_pub()) {
            return Some(SocketAddr::new(IpAddr::V4(lease.ip), port));
        }
        let ip: IpAddr = ip.parse().ok()?;
        Some(SocketAddr::new(
            if ip.is_unspecified() {
                IpAddr::V4(Ipv4Addr::LOCALHOST)
            } else {
                ip
            },
            port,
        ))
    }

    async fn players(&self, server: &Server, spec: &SleepSpec) -> Option<u32> {
        let port = server.with_spec(|s| s.allocation.port).await;
        match spec.protocol.as_str() {
            "minecraft" => minecraft_players(self.reach(server, port).await?)
                .await
                .ok(),
            "a2s" => a2s_players(self.reach(server, spec.query_port.unwrap_or(port)).await?)
                .await
                .ok(),
            _ => None,
        }
    }

    /// Server schlafen legen: sauber stoppen, dann auf dem Port lauschen.
    async fn fall_asleep(self: &Arc<Self>, server: Arc<Server>, minutes: u32) {
        server.daemon_msg(format!("Schlafmodus: seit {minutes} Minuten ist niemand online – der Server schläft und startet, sobald sich jemand verbindet"));
        if let Err(e) = self.power(server.clone(), PowerAction::Stop).await {
            server.daemon_msg(format!("Schlafmodus: Stoppen fehlgeschlagen ({e:#})"));
            return;
        }
        self.set_sleeping(&server, true).await;
        self.spawn_listener(server);
    }

    pub(crate) async fn set_sleeping(&self, server: &Server, on: bool) {
        let mut spec = server.spec().await;
        if spec.sleeping != on {
            spec.sleeping = on;
            let _ = self.save_spec(&spec).await;
            server.replace_spec(spec).await;
        }
    }

    /// Weck-Listener starten (auch nach einem Neustart des Nodes).
    pub(crate) fn spawn_listener(self: &Arc<Self>, server: Arc<Server>) {
        let mgr = self.clone();
        let id = server.id;
        let handle = tokio::spawn(async move {
            let (spec, ip, port) = server
                .with_spec(|s| (s.sleep.clone(), s.allocation.ip.clone(), s.allocation.port))
                .await;
            let Some(spec) = spec else { return };
            let ip: IpAddr = ip.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
            let bind = SocketAddr::new(ip, port);
            let query = spec.query_port.map(|q| SocketAddr::new(ip, q));
            // Port kann kurz nach dem Stopp noch belegt sein.
            let mut tries = 0;
            let res = loop {
                match listen(&spec.protocol, bind, query).await {
                    Err(e)
                        if tries < 10
                            && e.downcast_ref::<std::io::Error>()
                                .is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse) =>
                    {
                        tries += 1;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                    r => break r,
                }
            };
            mgr.sleepers.lock().unwrap().remove(&id);
            match res {
                Ok(()) => {
                    server.daemon_msg("Schlafmodus: jemand will spielen – Server wird gestartet");
                    mgr.set_sleeping(&server, false).await;
                    let _ = mgr.power(server, PowerAction::Start).await;
                }
                Err(e) => server.daemon_msg(format!("Schlafmodus: Lauschen auf Port {port} nicht möglich ({e:#}) – Server bitte manuell starten")),
            }
        });
        if let Some(old) = self.sleepers.lock().unwrap().insert(id, handle) {
            old.abort();
        }
    }

    /// Lauschen beenden (manueller Start, Stopp, Löschen, Schlafmodus aus). Wartet, bis der Port frei ist.
    pub(crate) async fn wake_cancel(&self, server: &Server) {
        let handle = self.sleepers.lock().unwrap().remove(&server.id);
        if let Some(h) = handle {
            h.abort();
            let _ = h.await;
        }
        self.set_sleeping(server, false).await;
    }
}

/// Prüft jede Minute laufende Server mit Schlafmodus.
pub async fn sleep_loop(mgr: Arc<Manager>) {
    let mut idle: std::collections::HashMap<Uuid, Instant> = Default::default();
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        for server in mgr.list().await {
            let spec = server.with_spec(|s| s.sleep.clone()).await;
            let Some(spec) = spec.filter(|_| server.state() == State::Running) else {
                idle.remove(&server.id);
                continue;
            };
            match mgr.players(&server, &spec).await {
                Some(0) => {
                    let since = *idle.entry(server.id).or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_secs(spec.minutes as u64 * 60) {
                        idle.remove(&server.id);
                        let (m, s) = (mgr.clone(), server.clone());
                        tokio::spawn(async move { m.fall_asleep(s, spec.minutes).await });
                    }
                }
                _ => {
                    idle.remove(&server.id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn minecraft_ping_against_own_listener() {
        // Schlafender Server beantwortet den Ping – unser eigener Client liest 0 Spieler.
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            handle_minecraft(s).await.unwrap()
        });
        assert_eq!(minecraft_players(addr).await.unwrap(), 0);
        assert!(!srv.await.unwrap(), "Ping weckt nicht");
        // Login weckt.
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            handle_minecraft(s).await.unwrap()
        });
        let mut c = TcpStream::connect(addr).await.unwrap();
        let mut hs = Vec::new();
        write_varint(&mut hs, 767);
        hs.extend(mc_string("x"));
        hs.extend(25565u16.to_be_bytes());
        write_varint(&mut hs, 2);
        c.write_all(&packet(0, &hs)).await.unwrap();
        let p = read_packet(&mut c, 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&p).contains("erneut verbinden"));
        assert!(srv.await.unwrap(), "Login weckt");
    }

    #[test]
    fn varint_roundtrip() {
        for v in [0, 1, 127, 128, 255, 25565, 2097151, 767] {
            let mut b = Vec::new();
            write_varint(&mut b, v);
            let mut pos = 0;
            assert_eq!(varint_at(&b, &mut pos).unwrap(), v);
        }
    }
}
