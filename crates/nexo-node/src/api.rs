//! HTTP-/WebSocket-API des Node-Daemons (wird vom Panel angesprochen).

use crate::{
    files::SafeRoot,
    runtime::HostInfo,
    server::{CreateServer, Event, Manager, PowerAction, Server, UpdateServer},
};
use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Path, Query, Request, State,
    },
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

const MAX_FILE_READ: u64 = 16 * 1024 * 1024;
const MAX_FILE_WRITE_LARGE: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub mgr: Arc<Manager>,
    pub host: HostInfo,
    /// Fehlgeschlagene Anmeldungen pro IP (Sperre gegen Brute-Force).
    pub failures: Arc<
        std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, (u32, std::time::Instant)>>,
    >,
    /// Optional: nur diese Netze dürfen die API nutzen (`NODE_API_ALLOW`, z. B. IP des Panels).
    pub allow: Arc<Vec<(std::net::IpAddr, u8)>>,
    pub panel: Arc<crate::panel_link::PanelClient>,
}

const MAX_FAILURES: u32 = 10;
const FAILURE_WINDOW_SECS: u64 = 600;

/// Parst `1.2.3.4, 10.0.0.0/8, ::1` in (Adresse, Präfixlänge).
pub fn parse_allow(spec: &str) -> anyhow::Result<Vec<(std::net::IpAddr, u8)>> {
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (ip, len) = s.split_once('/').unwrap_or((s, ""));
            let ip: std::net::IpAddr = ip
                .parse()
                .map_err(|_| anyhow::anyhow!("NODE_API_ALLOW: ungültige IP {s}"))?;
            let max = if ip.is_ipv4() { 32 } else { 128 };
            let len = if len.is_empty() {
                max
            } else {
                len.parse()
                    .map_err(|_| anyhow::anyhow!("NODE_API_ALLOW: ungültiges Präfix {s}"))?
            };
            anyhow::ensure!(len <= max, "NODE_API_ALLOW: Präfix zu groß in {s}");
            Ok((ip, len))
        })
        .collect()
}

fn in_net(ip: std::net::IpAddr, (net, len): (std::net::IpAddr, u8)) -> bool {
    let ip = match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    match (ip, net) {
        (std::net::IpAddr::V4(a), std::net::IpAddr::V4(b)) => {
            len == 0 || (u32::from(a) ^ u32::from(b)) >> (32 - len as u32) == 0
        }
        (std::net::IpAddr::V6(a), std::net::IpAddr::V6(b)) => {
            len == 0 || (u128::from(a) ^ u128::from(b)) >> (128 - len as u32) == 0
        }
        _ => false,
    }
}

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError(StatusCode::BAD_REQUEST, format!("{e:#}"))
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Server nicht gefunden".into())
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/system", get(system))
        .route("/api/system/update", get(update_status).post(start_update))
        .route(
            "/api/system/database",
            get(database_status).post(database_setup),
        )
        .route("/api/images/prefetch", post(prefetch_images))
        .route("/api/panel", axum::routing::put(set_panel))
        .route("/api/network", axum::routing::put(set_network))
        .route("/api/cache", axum::routing::put(set_cache))
        .route("/api/servers", get(list_servers).post(create_server))
        .route("/api/status", get(status_all))
        .route(
            "/api/servers/{id}",
            get(get_server).delete(delete_server).patch(update_server),
        )
        .route("/api/servers/{id}/install", post(reinstall))
        .route("/api/servers/{id}/workshop", post(workshop))
        .route(
            "/api/servers/{id}/backups",
            get(backups_list).post(backup_create),
        )
        .route(
            "/api/servers/{id}/backups/{bid}",
            axum::routing::delete(backup_delete),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/contents",
            get(backup_contents).post(backup_contents_sealed),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/restore",
            post(backup_restore),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/download",
            get(backup_download),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/upload",
            post(backup_upload),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/drop-local",
            post(backup_drop_local),
        )
        .route(
            "/api/servers/{id}/backups/{bid}/receive",
            axum::routing::put(backup_receive).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/api/servers/{id}/power", post(power))
        .route("/api/servers/{id}/command", post(command))
        .route("/api/servers/{id}/logs", get(logs))
        .route("/api/servers/{id}/query", get(query))
        .route("/api/servers/{id}/ws", get(websocket))
        .route("/api/servers/{id}/desktop", get(desktop_info))
        .route("/api/servers/{id}/desktop/ws", get(desktop_ws))
        .route("/api/servers/{id}/files/list", get(files_list))
        // Uploads bis 16 MB (wie im Panel); axum begrenzt sonst auf 2 MB.
        .route(
            "/api/servers/{id}/files/contents",
            get(files_read)
                .put(files_write)
                .layer(axum::extract::DefaultBodyLimit::max(
                    MAX_FILE_READ as usize + 64 * 1024,
                )),
        )
        // Große Dateien (z. B. Mods mit eingebetteten Grafiken) – nur Schreiben, bis 256 MB.
        .route(
            "/api/servers/{id}/files/contents-large",
            axum::routing::put(files_write)
                .layer(axum::extract::DefaultBodyLimit::max(MAX_FILE_WRITE_LARGE)),
        )
        .route("/api/servers/{id}/files/delete", post(files_delete))
        .route("/api/servers/{id}/files/fetch", post(files_fetch))
        .route("/api/servers/{id}/files/mkdir", post(files_mkdir))
        .route("/api/servers/{id}/files/rename", post(files_rename))
        .route("/api/servers/{id}/files/compress", post(files_compress))
        .route("/api/servers/{id}/files/decompress", post(files_decompress))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state);
    Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({ "service": "node", "version": nexo_common::VERSION })) }),
        )
        .merge(api)
}

/// Nur das Panel darf die Node-API nutzen: Bearer-Token im Header (nie in der URL, damit er
/// nicht in Logs landet), Sperre nach wiederholten Fehlversuchen, optional IP-Freigabeliste.
async fn auth(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let ip = peer.ip();
    if !s.allow.is_empty() && !s.allow.iter().any(|n| in_net(ip, *n)) {
        return ApiError(StatusCode::FORBIDDEN, "nicht freigegeben".into()).into_response();
    }
    {
        let mut f = s.failures.lock().unwrap();
        f.retain(|_, (_, t)| t.elapsed().as_secs() < FAILURE_WINDOW_SECS);
        if f.get(&ip).is_some_and(|(n, _)| *n >= MAX_FAILURES) {
            return ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "zu viele Fehlversuche".into(),
            )
            .into_response();
        }
    }
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if bool::from(given.as_bytes().ct_eq(s.mgr.cfg.token.as_bytes())) {
        next.run(req).await
    } else {
        let mut f = s.failures.lock().unwrap();
        let e = f.entry(ip).or_insert((0, std::time::Instant::now()));
        e.0 += 1;
        if e.0 == MAX_FAILURES {
            tracing::warn!(%ip, "Node-API: IP nach {MAX_FAILURES} Fehlversuchen für {} min gesperrt", FAILURE_WINDOW_SECS / 60);
        }
        ApiError(StatusCode::UNAUTHORIZED, "nicht autorisiert".into()).into_response()
    }
}

/// Das Panel teilt beim Verbinden seine Adresse und die Node-ID mit (für SFTP-Anmeldungen).
async fn set_panel(
    State(s): State<AppState>,
    Json(link): Json<crate::panel_link::PanelLink>,
) -> ApiResult<StatusCode> {
    s.panel.set(link)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Eingangs-Firewall des Hosts erkennen (für den Schlafmodus müssen die Spieler-Ports auf dem Node
/// selbst erreichbar sein – nicht nur weitergeleitet). Ergebnis 5 Minuten zwischengespeichert.
async fn firewall() -> &'static str {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, &'static str)>> =
        std::sync::Mutex::new(None);
    if let Some((at, v)) = *CACHE.lock().unwrap() {
        if at.elapsed() < std::time::Duration::from_secs(300) {
            return v;
        }
    }
    let run = |cmd: &'static str, args: &'static [&'static str]| async move {
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            tokio::process::Command::new(cmd).args(args).output(),
        )
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
    };
    let kind = if run("ufw", &["status"]).await.contains("Status: active") {
        "ufw"
    } else if run("firewall-cmd", &["--state"]).await.trim() == "running" {
        "firewalld"
    } else {
        // Eigene nftables-Regeln mit „policy drop“ am Eingang (außer unseren eigenen Tabellen).
        let rules = run("nft", &["list", "ruleset"]).await;
        let mut table = String::new();
        let mut found = false;
        for line in rules.lines() {
            let l = line.trim();
            if let Some(t) = l.strip_prefix("table ") {
                table = t.to_string();
            }
            if l.contains("hook input") && l.contains("policy drop") && !table.contains("nexoforge")
            {
                found = true;
            }
        }
        if found {
            "nftables"
        } else {
            "none"
        }
    };
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), kind));
    kind
}

async fn system(State(s): State<AppState>, ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>) -> Json<Value> {
    let bind = &s.mgr.cfg.bind;
    Json(json!({
        // Wer darf die Node-API nutzen? `caller` ist die Adresse, von der das Panel gerade kommt
        // (das Panel schlägt damit NODE_API_ALLOW vor).
        "api_allow": { "restricted": !s.allow.is_empty(), "local_only": bind.starts_with("127.") || bind.starts_with("[::1]"), "caller": peer.ip().to_canonical().to_string() },
        "firewall": firewall().await,
        "version": nexo_common::VERSION, "host": s.host, "network_mode": s.mgr.network_mode(), "apparmor": s.mgr.apparmor, "panel_linked": s.panel.linked(),
        "quota": if s.mgr.quota_kernel { "kernel" } else { "measured" },
        "self_update": std::path::Path::new(UPDATE_SCRIPT).exists(),
        "usage": host_usage(&s.mgr.cfg.data_root),
        "ipv6": { "enabled": s.mgr.ipv6_enabled(), "addresses": crate::net::Network::public_ipv6() },
        "listen_ports": host_listen_ports(),
        "reserved_ports": s.mgr.reserved_ports(),
        "cache_limit_percent": crate::cache::limit(),
    }))
}

/// Ports, auf denen Programme des Hosts lauschen (TCP LISTEN, gebundenes UDP) – das Panel
/// vergibt diese nicht automatisch an Gameserver. Container haben eigene Netze und zählen nicht.
fn host_listen_ports() -> Vec<u16> {
    crate::ready::listening_ports(std::path::Path::new("/proc/net")).into_iter().collect()
}

/// Tatsächliche Auslastung des Hosts (für Überbuchungs-Empfehlungen im Panel): belegter RAM
/// (MemTotal − MemAvailable, also ohne freigebbaren Cache) und Last der letzten Minute.
fn host_usage(data_root: &std::path::Path) -> Value {
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |name: &str| {
        meminfo
            .lines()
            .find_map(|l| {
                l.strip_prefix(name)?
                    .trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0)
    };
    let (total, available, free) = (kb("MemTotal:"), kb("MemAvailable:"), kb("MemFree:"));
    let load1 = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0);
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0);
    let (disk_total, disk_used) = disk_usage(data_root).unwrap_or((0, 0));
    let (rx, tx) = net_counters();
    json!({
        "memory_total_mb": total / 1024, "memory_used_mb": total.saturating_sub(available) / 1024,
        // Datei-Zwischenspeicher: gibt Linux bei Bedarf sofort frei. Belegt + Cache = was Proxmox als „verwendet“ zeigt.
        "memory_cache_mb": available.saturating_sub(free) / 1024, "load1": load1,
        // Datei-Cache, wie ihn die Cache-Grenze misst (siehe cache.rs).
        "file_cache_mb": crate::cache::usage_kb(&meminfo).0 / 1024,
        "cpu_percent": cpu_percent(), "disk_total_mb": disk_total >> 20, "disk_used_mb": disk_used >> 20,
        "net_rx_bytes": rx, "net_tx_bytes": tx, "uptime_secs": uptime as u64,
    })
}

/// Messwerte von /proc/stat (Zeitpunkt, idle, gesamt) der letzten gut 5 Minuten.
static CPU_SAMPLES: std::sync::Mutex<std::collections::VecDeque<(std::time::Instant, u64, u64)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

fn read_cpu() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let nums: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    let idle = nums.get(3)? + nums.get(4).copied().unwrap_or(0);
    Some((idle, nums.iter().take(8).sum()))
}

/// Misst die Host-CPU alle 10 s im Hintergrund (unabhängig davon, wer wie oft abfragt).
pub fn spawn_cpu_sampler() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tick.tick().await;
            if let Some((idle, total)) = read_cpu() {
                let mut s = CPU_SAMPLES.lock().unwrap();
                s.push_back((std::time::Instant::now(), idle, total));
                while s.len() > 32 {
                    s.pop_front();
                }
            }
        }
    });
}

/// Durchschnittliche CPU-Auslastung des Hosts über die letzten 5 Minuten (bzw. seit dem Start).
fn cpu_percent() -> Option<f64> {
    let s = CPU_SAMPLES.lock().unwrap();
    let (_, li, lt) = *s.back()?;
    let (_, pi, pt) = *s.iter().find(|(at, ..)| at.elapsed() <= std::time::Duration::from_secs(305))?;
    let (di, dt) = (li.saturating_sub(pi), lt.saturating_sub(pt));
    (dt > 0).then(|| ((dt - di.min(dt)) as f64 * 100.0 / dt as f64 * 10.0).round() / 10.0)
}

/// Belegter Platz auf dem Dateisystem der Server-Daten (Gesamt, belegt) in Bytes.
fn disk_usage(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: gültiger, nullterminierter Pfad und ein vollständig initialisierter Puffer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    let total = st.f_blocks as u64 * frsize;
    Some((total, total.saturating_sub(st.f_bfree as u64 * frsize)))
}

/// Empfangene/gesendete Bytes der Schnittstelle mit der Standardroute (ohne Container-Netze).
fn net_counters() -> (u64, u64) {
    let route = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let Some(iface) = route.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.get(1) == Some(&"00000000")).then(|| f[0].to_string())
    }) else {
        return (0, 0);
    };
    let dev = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
    dev.lines()
        .find_map(|l| {
            let (name, rest) = l.split_once(':')?;
            if name.trim() != iface {
                return None;
            }
            let f: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            Some((*f.first()?, *f.get(8)?))
        })
        .unwrap_or((0, 0))
}

/// Vom Installer mitgeliefertes Skript (aus dem signierten Release-Paket) und sein Protokoll.
const UPDATE_SCRIPT: &str = "/usr/local/lib/nexoforge/node/current/install.sh";
const UPDATE_LOG: &str = "/var/log/nexoforge-update.log";
const UPDATE_UNIT: &str = "nexoforge-node-update";

async fn update_running() -> bool {
    tokio::process::Command::new("systemctl")
        .args(["is-active", "--quiet", UPDATE_UNIT])
        .status()
        .await
        .is_ok_and(|s| s.success())
}

async fn update_status() -> Json<Value> {
    let log = tokio::fs::read(UPDATE_LOG).await.ok().map(|b| {
        let text = String::from_utf8_lossy(&b[b.len().saturating_sub(6 * 1024)..]).into_owned();
        strip_ansi(&text)
    });
    let last_success = log.as_deref().and_then(|t| {
        t.lines()
            .rev()
            .find_map(|l| l.strip_prefix("NEXOFORGE_UPDATE_DONE"))
            .map(|c| c.trim() == "0")
    });
    let running = update_running().await;
    Json(
        json!({ "version": nexo_common::VERSION, "running": running, "last_success": if running { None } else { last_success }, "log": log }),
    )
}

pub(crate) fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Update per Knopfdruck aus dem Panel: startet das Installationsskript (Update-Modus) als eigene
/// systemd-Unit – so läuft es weiter, wenn der Daemon dabei neu startet. Laufende Gameserver
/// (eigene Shim-Units) laufen während des Updates durchgehend weiter.
async fn start_update() -> ApiResult<(StatusCode, Json<Value>)> {
    if !std::path::Path::new(UPDATE_SCRIPT).exists() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Node wurde nicht mit dem Installer eingerichtet – Update bitte manuell ausführen"
                .into(),
        ));
    }
    if update_running().await {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Es läuft bereits ein Update".into(),
        ));
    }
    let cmd = format!("/bin/bash {UPDATE_SCRIPT} update; echo \"NEXOFORGE_UPDATE_DONE $?\"");
    let out = tokio::process::Command::new("systemd-run")
        .args([
            &format!("--unit={UPDATE_UNIT}"),
            "--collect",
            "--quiet",
            "--property=TimeoutStartSec=20min",
            &format!("--property=StandardOutput=truncate:{UPDATE_LOG}"),
            "--property=StandardError=inherit",
            "/bin/sh",
            "-c",
            &cmd,
        ])
        .output()
        .await
        .map_err(|e| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Update konnte nicht gestartet werden: {e}"),
            )
        })?;
    if !out.status.success() {
        return Err(ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!(
                "Update konnte nicht gestartet werden: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    tracing::info!("Update gestartet");
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

#[derive(Deserialize)]
struct PrefetchReq {
    images: Vec<String>,
}

/// Images der Gems vorab laden (Panel schickt die Liste; läuft im Hintergrund).
async fn prefetch_images(
    State(s): State<AppState>,
    Json(req): Json<PrefetchReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if req.images.len() > 200 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Zu viele Images".into()));
    }
    s.mgr.set_wanted_images(&req.images);
    let queued = s.mgr.prefetch_images(req.images);
    Ok((StatusCode::ACCEPTED, Json(json!({ "queued": queued }))))
}

fn install_script() -> String {
    nexo_common::env_or("NODE_INSTALL_SCRIPT", UPDATE_SCRIPT)
}

/// MariaDB des Nodes: Stand + Zugangsdaten des Panel-Kontos (siehe `database.rs`).
async fn database_status(State(s): State<AppState>) -> Json<Value> {
    let mut st = crate::database::status(&s.mgr.cfg.data_root).await;
    st["internal_host"] = json!(s.mgr.mysql_internal_host());
    if let Err(e) = s.mgr.refresh_database().await {
        tracing::error!("Firewall für MariaDB: {e:#}");
    }
    Json(st)
}

/// MariaDB per Knopfdruck einrichten; das Verwaltungskonto gilt nur für die IP des Panels.
#[derive(Deserialize, Default)]
struct DatabaseSetupReq {
    /// Adresse, unter der das Panel den Node erreicht (kommt ins TLS-Zertifikat der MariaDB).
    #[serde(default)]
    tls_host: Option<String>,
}

async fn database_setup(
    State(_s): State<AppState>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    body: Option<Json<DatabaseSetupReq>>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let req = body.map(|b| b.0).unwrap_or_default();
    crate::database::start(&install_script(), addr.ip(), req.tls_host.as_deref())
        .await
        .map_err(|e| ApiError(StatusCode::CONFLICT, e))?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

#[derive(Deserialize)]
struct NetworkReq {
    ipv6: bool,
}

#[derive(Deserialize)]
struct CacheReq {
    limit_percent: u8,
}

/// Grenze für den Datei-Cache setzen (Panel → Nodes): 0 = aus, sonst 10–90 % vom RAM.
async fn set_cache(State(s): State<AppState>, Json(req): Json<CacheReq>) -> ApiResult<StatusCode> {
    crate::cache::set(&s.mgr.cfg.data_root, req.limit_percent).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// IPv6 für Gameserver an/aus (Panel → Nodes).
async fn set_network(
    State(s): State<AppState>,
    Json(req): Json<NetworkReq>,
) -> ApiResult<StatusCode> {
    s.mgr.set_ipv6(req.ipv6).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn server_json(server: &Server) -> Value {
    let (state, stats, disk) = (server.state(), server.stats(), server.disk_used());
    server
        .with_spec(|spec| {
            json!({
                "id": spec.id,
                "name": spec.name,
                "state": state,
                "installed": spec.installed,
                "install_waiting": spec.install_waiting,
                "image": spec.image,
                "template": spec.template.name,
                "limits": spec.limits,
                "allocation": spec.allocation,
                "env": spec.env,
                "sleeping": spec.sleeping,
                "stats": stats,
                "disk": { "used_bytes": disk, "limit_bytes": spec.limits.disk_mb * 1024 * 1024 },
            })
        })
        .await
}

/// Schlanker Zustand aller Server (Listen und Webhook-Wächter des Panels fragen das oft ab).
async fn status_all(State(s): State<AppState>) -> Json<Vec<Value>> {
    let mut out = Vec::new();
    for server in s.mgr.list().await {
        let (installed, disk_limit, sleeping) = server
            .with_spec(|spec| {
                (
                    spec.installed,
                    spec.limits.disk_mb * 1024 * 1024,
                    spec.sleeping,
                )
            })
            .await;
        let last_exit = *server.last_exit.lock().unwrap();
        let h = server.health();
        out.push(json!({ "id": server.id, "state": server.state(), "installed": installed, "sleeping": sleeping,
            "last_exit": last_exit.map(|(at, kind)| json!({ "at": at, "kind": kind })),
            "health": { "install": h.install.map(|(at, ok)| json!({ "at": at, "ok": ok })), "start": h.start.map(|(at, ok)| json!({ "at": at, "ok": ok })), "starting_since": h.starting_since }, "stats": server.stats(), "disk": { "used_bytes": server.disk_used(), "limit_bytes": disk_limit } }));
    }
    Json(out)
}

async fn find(s: &AppState, id: Uuid) -> ApiResult<Arc<Server>> {
    s.mgr.get(id).await.ok_or_else(not_found)
}

async fn list_servers(State(s): State<AppState>) -> Json<Vec<Value>> {
    let mut out = Vec::new();
    for server in s.mgr.list().await {
        out.push(server_json(&server).await);
    }
    Json(out)
}

async fn create_server(
    State(s): State<AppState>,
    Json(req): Json<CreateServer>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let server = s.mgr.create(req).await?;
    Ok((StatusCode::CREATED, Json(server_json(&server).await)))
}

async fn get_server(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    Ok(Json(server_json(&*find(&s, id).await?).await))
}

async fn update_server(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateServer>,
) -> ApiResult<StatusCode> {
    find(&s, id).await?;
    s.mgr.update(id, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_server(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    // Eigene Aufgabe: Große Server brauchen zum Löschen länger, als das Panel wartet. Bricht die
    // Verbindung ab, wird trotzdem fertig gelöscht (sonst bliebe ein halb gelöschter Server zurück).
    let mgr = s.mgr.clone();
    tokio::spawn(async move { mgr.delete(id).await })
        .await
        .map_err(|e| anyhow::anyhow!("Löschen abgebrochen: {e}"))??;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
struct InstallReq {
    /// Vorher ein Backup mit dieser ID erstellen.
    #[serde(default)]
    backup_id: Option<Uuid>,
    /// Vor der Installation alle Dateien löschen (Spielwechsel).
    #[serde(default)]
    wipe: bool,
}

async fn reinstall(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    body: Option<Json<InstallReq>>,
) -> ApiResult<StatusCode> {
    let server = find(&s, id).await?;
    let req = body.unwrap_or_default().0;
    s.mgr
        .spawn_install_with_backup(server, req.backup_id, req.wipe);
    Ok(StatusCode::ACCEPTED)
}

/// Steam-Workshop-Mods laden; antwortet erst, wenn alles geladen ist (kann dauern).
async fn workshop(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(job): Json<crate::workshop::WorkshopJob>,
) -> ApiResult<Json<Vec<crate::workshop::ItemResult>>> {
    let server = find(&s, id).await?;
    Ok(Json(s.mgr.workshop(server, job).await?))
}

// ---------------- Backups ----------------

async fn backups_list(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<crate::backup::BackupInfo>>> {
    find(&s, id).await?;
    Ok(Json(s.mgr.backups(id).await?))
}

async fn backup_create(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<crate::backup::CreateBackup>,
) -> ApiResult<StatusCode> {
    let server = find(&s, id).await?;
    s.mgr.start_backup(server, req).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn backup_delete(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    find(&s, id).await?;
    s.mgr.delete_backup(id, bid).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UrlQuery {
    url: Option<String>,
}

async fn backup_contents(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Query(q): Query<UrlQuery>,
) -> ApiResult<Json<Value>> {
    let server = find(&s, id).await?;
    Ok(Json(json!(
        s.mgr.backup_contents(&server, bid, q.url, None).await?
    )))
}

#[derive(Deserialize)]
struct SealedContentsReq {
    url: String,
    key: String,
}

/// Inhalt eines verschlüsselten Backups im externen Speicher (Schlüssel im Body statt in der URL).
async fn backup_contents_sealed(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Json(req): Json<SealedContentsReq>,
) -> ApiResult<Json<Value>> {
    let server = find(&s, id).await?;
    Ok(Json(json!(
        s.mgr
            .backup_contents(&server, bid, Some(req.url), Some(req.key))
            .await?
    )))
}

#[derive(Deserialize)]
struct RestoreReq {
    #[serde(default)]
    paths: Vec<String>,
    /// Archiv liegt nur extern: vorab signierter Download-Link.
    #[serde(default)]
    url: Option<String>,
    /// Schlüssel für verschlüsselte Archive im externen Speicher (hex).
    #[serde(default)]
    key: Option<String>,
    /// Archiv nach dem Entpacken sofort löschen (Umzug: wird danach nicht mehr gebraucht).
    #[serde(default)]
    discard: bool,
}

async fn backup_restore(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Json(req): Json<RestoreReq>,
) -> ApiResult<StatusCode> {
    let server = find(&s, id).await?;
    s.mgr
        .restore_backup(server, bid, req.paths, req.url, req.key, req.discard)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

async fn backup_upload(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Json(req): Json<crate::backup::UploadReq>,
) -> ApiResult<Json<Value>> {
    find(&s, id).await?;
    let encrypted = req.key.is_some();
    s.mgr.start_upload(id, bid, req).await?;
    // Das Panel merkt sich nur dann „verschlüsselt“, wenn der Node es bestätigt (alte Nodes nicht).
    Ok(Json(json!({ "encrypted": encrypted })))
}

#[derive(Deserialize)]
struct ReceiveQuery {
    /// Archiv ist nur vorübergehend (Umzug) – darf später aufgeräumt werden.
    #[serde(default)]
    temp: bool,
}

async fn backup_receive(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
    Query(q): Query<ReceiveQuery>,
    body: axum::body::Body,
) -> ApiResult<Json<Value>> {
    find(&s, id).await?;
    let size = s.mgr.receive_backup(id, bid, body, q.temp).await?;
    Ok(Json(json!({ "size": size })))
}

async fn backup_drop_local(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    find(&s, id).await?;
    s.mgr.drop_local(id, bid).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn backup_download(
    State(s): State<AppState>,
    Path((id, bid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Response> {
    find(&s, id).await?;
    let path = s.mgr.backup_file(id, bid).await?;
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(anyhow::Error::from)?;
    let len = file.metadata().await.map_err(anyhow::Error::from)?.len();
    let stream = futures_util::stream::unfold(file, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 256 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(Bytes::from(buf)), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/gzip".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response())
}

#[derive(Deserialize)]
struct PowerReq {
    action: PowerAction,
}

async fn power(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<PowerReq>,
) -> ApiResult<StatusCode> {
    let server = find(&s, id).await?;
    // Power-Aktionen laufen im Hintergrund; Fortschritt kommt über WebSocket/Konsole.
    let mgr = s.mgr.clone();
    tokio::spawn(async move {
        if let Err(e) = mgr.power(server, req.action).await {
            tracing::warn!(server = %id, "Power-Aktion fehlgeschlagen: {e:#}");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct CommandReq {
    command: String,
}

async fn command(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<CommandReq>,
) -> ApiResult<StatusCode> {
    let server = find(&s, id).await?;
    s.mgr.command(&server, &req.command).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Minecraft-Server-Ping (laufender Server): Spieler online, Version, MOTD.
async fn query(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let server = find(&s, id).await?;
    if server.state() != crate::server::State::Running {
        return Ok(Json(json!({ "online": false })));
    }
    let port = server.with_spec(|sp| sp.allocation.port).await;
    let addr = s
        .mgr
        .reach(&server, port)
        .await
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "nicht erreichbar".into()))?;
    let st = crate::sleep::minecraft_status(addr)
        .await
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    Ok(Json(json!({
        "online": true,
        "players": st.pointer("/players/online"), "max": st.pointer("/players/max"),
        "sample": st.pointer("/players/sample").cloned().unwrap_or(json!([])),
        "version": st.pointer("/version/name"),
    })))
}

async fn logs(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<String>>> {
    Ok(Json(find(&s, id).await?.history()))
}

async fn websocket(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    let server = find(&s, id).await?;
    Ok(ws.on_upgrade(move |socket| ws_session(socket, s.mgr, server)))
}

async fn ws_session(mut socket: WebSocket, mgr: Arc<Manager>, server: Arc<Server>) {
    let mut rx = server.subscribe();
    let hello = [
        json!({"event": "history", "data": server.history()}),
        json!({"event": "status", "data": server.state()}),
        json!({"event": "stats", "data": server.stats()}),
    ];
    for msg in hello {
        if socket
            .send(Message::Text(msg.to_string().into()))
            .await
            .is_err()
        {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => {
                let ev = match ev {
                    Ok(ev) => ev,
                    Err(RecvError::Lagged(n)) => Event::Daemon(format!("{n} Konsolenzeilen übersprungen (zu schnell)")),
                    Err(RecvError::Closed) => break,
                };
                let Ok(text) = serde_json::to_string(&ev) else { continue };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                let data = v.get("data").and_then(Value::as_str).unwrap_or_default().to_string();
                let result = match v.get("event").and_then(Value::as_str) {
                    Some("command") => mgr.command(&server, &data).await,
                    Some("power") => match serde_json::from_value::<PowerAction>(Value::String(data)) {
                        Ok(action) => {
                            let (mgr, server) = (mgr.clone(), server.clone());
                            tokio::spawn(async move { let _ = mgr.power(server, action).await; });
                            Ok(())
                        }
                        Err(_) => Err(anyhow::anyhow!("unbekannte Power-Aktion")),
                    },
                    _ => Ok(()),
                };
                if let Err(e) = result {
                    let err = json!({"event": "error", "data": format!("{e:#}")});
                    if socket.send(Message::Text(err.to_string().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}

// ---------- Bildschirm (VNC im Container) ----------

/// Passwort + Bereitschaft für den Browser-Bildschirm (nur das Panel fragt das ab).
async fn desktop_info(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let server = find(&s, id).await?;
    let ready = s.mgr.desktop_addr(&server).await;
    Ok(Json(json!({
        "ready": ready.is_ok(),
        "reason": ready.err().map(|e| e.to_string()),
        "password": s.mgr.desktop_password(id),
    })))
}

/// Reicht VNC-Bytes 1:1 zwischen WebSocket (Panel) und dem VNC-Port im Container weiter.
async fn desktop_ws(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    let server = find(&s, id).await?;
    let addr = s
        .mgr
        .desktop_addr(&server)
        .await
        .map_err(|e| ApiError(StatusCode::CONFLICT, e.to_string()))?;
    let tcp = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::TcpStream::connect(addr),
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::CONFLICT,
            "Bildschirm antwortet nicht – läuft der Server schon?".into(),
        )
    })?
    .map_err(|_| {
        ApiError(
            StatusCode::CONFLICT,
            "Bildschirm noch nicht bereit – bitte kurz warten".into(),
        )
    })?;
    Ok(ws
        .max_message_size(4 << 20)
        .on_upgrade(move |socket| desktop_pump(socket, tcp)))
}

async fn desktop_pump(socket: WebSocket, tcp: tokio::net::TcpStream) {
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _ = tcp.set_nodelay(true);
    let (mut rd, mut wr) = tcp.into_split();
    let (mut tx, mut rx) = socket.split();
    let down = async {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx
                        .send(Message::Binary(Bytes::copy_from_slice(&buf[..n])))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
        let _ = tx.close().await;
    };
    let up = async {
        while let Some(Ok(msg)) = rx.next().await {
            let data = match msg {
                Message::Binary(b) => b,
                Message::Close(_) => break,
                _ => continue,
            };
            if wr.write_all(&data).await.is_err() {
                break;
            }
        }
    };
    tokio::select! { _ = down => {}, _ = up => {} }
}

// ---------- Dateien ----------

#[derive(Deserialize)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

async fn with_files<T: Send + 'static>(
    s: &AppState,
    id: Uuid,
    f: impl FnOnce(SafeRoot) -> anyhow::Result<T> + Send + 'static,
) -> ApiResult<T> {
    let root = s.mgr.files(id).await.ok_or_else(not_found)?;
    tokio::task::spawn_blocking(move || f(root))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(ApiError::from)
}

async fn files_list(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<PathQuery>,
) -> ApiResult<Json<Value>> {
    let entries = with_files(&s, id, move |r| r.list(&q.path)).await?;
    Ok(Json(json!(entries)))
}

async fn files_read(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<PathQuery>,
) -> ApiResult<Response> {
    let data = with_files(&s, id, move |r| r.read(&q.path, MAX_FILE_READ)).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], data).into_response())
}

async fn files_write(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<PathQuery>,
    body: Bytes,
) -> ApiResult<StatusCode> {
    s.mgr
        .check_space(id, body.len() as u64)
        .await
        .map_err(|e| ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")))?;
    with_files(&s, id, move |r| r.write(&q.path, &body)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn files_fetch(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<crate::fetch::FetchReq>,
) -> ApiResult<Json<Value>> {
    find(&s, id).await?;
    let size = s.mgr.fetch_file(id, req).await?;
    Ok(Json(json!({ "size": size })))
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

async fn files_delete(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<PathBody>,
) -> ApiResult<StatusCode> {
    if b.path.trim_matches('/').is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Wurzelverzeichnis kann nicht gelöscht werden".into(),
        ));
    }
    with_files(&s, id, move |r| r.delete(&b.path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn files_mkdir(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<PathBody>,
) -> ApiResult<StatusCode> {
    with_files(&s, id, move |r| r.mkdir(&b.path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
}

async fn files_rename(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<RenameBody>,
) -> ApiResult<StatusCode> {
    with_files(&s, id, move |r| r.rename(&b.from, &b.to)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Höchstens zwei Pack-/Entpack-Vorgänge gleichzeitig pro Node (CPU und Platte schonen).
static ARCHIVE_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

async fn archive_job<F>(s: &AppState, id: Uuid, f: F) -> ApiResult<Json<Value>>
where
    F: FnOnce(SafeRoot, u64) -> anyhow::Result<crate::archive::Stats> + Send + 'static,
{
    let _slot = ARCHIVE_SLOTS
        .acquire()
        .await
        .map_err(|e| ApiError(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))?;
    let budget = s
        .mgr
        .space_budget(id)
        .await
        .map_err(|e| ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")))?;
    let stats = with_files(s, id, move |r| f(r, budget)).await?;
    s.mgr.add_disk_used(id, stats.bytes).await;
    Ok(Json(json!(stats)))
}

#[derive(Deserialize)]
struct CompressBody {
    #[serde(default)]
    root: String,
    files: Vec<String>,
}

async fn files_compress(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<CompressBody>,
) -> ApiResult<Json<Value>> {
    archive_job(&s, id, move |r, budget| r.compress(&b.root, &b.files, budget)).await
}

#[derive(Deserialize)]
struct DecompressBody {
    #[serde(default)]
    root: String,
    file: String,
}

async fn files_decompress(
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    Json(b): Json<DecompressBody>,
) -> ApiResult<Json<Value>> {
    archive_job(&s, id, move |r, budget| {
        let archive = std::path::Path::new(&b.root).join(&b.file);
        r.extract(archive.to_str().unwrap_or_default(), &b.root, budget)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_list_matching() {
        let nets = parse_allow("203.0.113.10, 10.0.0.0/8, 2001:db8::/32").unwrap();
        let ok = |ip: &str| nets.iter().any(|n| in_net(ip.parse().unwrap(), *n));
        assert!(ok("203.0.113.10"));
        assert!(!ok("203.0.113.11"));
        assert!(ok("10.200.1.1"));
        assert!(ok("::ffff:10.1.2.3")); // IPv4 über IPv6-Socket
        assert!(ok("2001:db8::1"));
        assert!(!ok("2001:db9::1"));
        assert!(parse_allow("300.1.1.1").is_err());
        assert!(parse_allow("").unwrap().is_empty());
    }
}
