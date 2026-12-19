//! Verwaltung der Gameserver: Installation, Start/Stop, Konsole und Statistiken.

use crate::{
    config::{NetworkMode, NodeConfig},
    configfiles,
    files::SafeRoot,
    image::{ImageInfo, ImageStore},
    net::{Lease, Network},
    runtime::{read_cgroup_stats, BindMount, ContainerSpec, Limits, Runtime},
    shim::{self, ClientMsg, ShimConn, ShimMsg},
};
use anyhow::{anyhow, bail, Context, Result};
use nexo_common::template::{render_placeholders, StopAction, Template};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    net::unix::OwnedWriteHalf,
    sync::{broadcast, watch, Mutex, RwLock},
};
use uuid::Uuid;

use crate::shim::{History, MAX_LINE_BYTES};
const RUN_ROOT: &str = "/run/nexoforge/containers";
const SHIM_DIR: &str = "/run/nexoforge/shims";
/// Höchstdauer einer Installation und Größe ihres Protokolls.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Updates vor dem Start sollen kurz sein; hängt eines, startet der Server trotzdem.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Art eines Skriptlaufs im Installer-Container.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScriptKind {
    Install,
    Update,
    /// Steam-Workshop-Mods laden (siehe `workshop.rs`)
    Workshop,
}
const INSTALL_LOG_MAX: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Offline,
    Installing,
    Starting,
    Running,
    Stopping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Allocation {
    pub ip: String,
    pub port: u16,
    #[serde(default)]
    pub additional_ports: Vec<u16>,
}

impl Allocation {
    fn ports(&self) -> Vec<u16> {
        let mut p = vec![self.port];
        p.extend(
            self.additional_ports
                .iter()
                .copied()
                .filter(|x| *x != self.port),
        );
        p
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerSpec {
    pub id: Uuid,
    pub name: String,
    pub template: Template,
    pub image: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub limits: Limits,
    pub allocation: Allocation,
    #[serde(default)]
    pub installed: bool,
    /// Eigene Host-UID/GID dieses Servers (Prozesse und Dateien).
    #[serde(default)]
    pub uid: u32,
    /// Schlafmodus (vom Panel gesetzt) und ob der Server gerade schläft.
    #[serde(default)]
    pub sleep: Option<crate::sleep::SleepSpec>,
    #[serde(default)]
    pub sleeping: bool,
    /// Auto-Update-Schalter bei Gems ohne eigene `AUTO_UPDATE`-Variable (z. B. Minecraft): steht
    /// nicht in den Variablen. `None` = nie umgeschaltet (Standard: an).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// Installation zurückgestellt, weil der Kunde eine dafür nötige Lizenz (Gem-Variable mit
    /// `license_install`) noch nicht eingetragen hat – startet automatisch, sobald sie da ist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub install_waiting: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub memory_bytes: u64,
    pub memory_limit_bytes: u64,
    pub cpu_percent: f64,
    pub pids: u64,
    pub uptime_secs: u64,
    #[serde(default)]
    pub disk_bytes: u64,
    #[serde(default)]
    pub disk_limit_bytes: u64,
    /// Netzwerk-Traffic seit dem Start (Bytes): eingehend (Spieler → Server) und ausgehend.
    #[serde(default)]
    pub net_rx_bytes: u64,
    #[serde(default)]
    pub net_tx_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Event {
    Console(String),
    Status(State),
    Stats(Stats),
    /// Meldungen des Daemons selbst (Image wird geladen, Absturz …).
    Daemon(String),
}

pub struct Server {
    pub id: Uuid,
    spec: RwLock<ServerSpec>,
    state: watch::Sender<State>,
    events: broadcast::Sender<Event>,
    history: std::sync::Mutex<History>,
    /// Verbindung zum Shim (stdin des Gameservers).
    shim: Mutex<Option<OwnedWriteHalf>>,
    pub(crate) power: Mutex<()>,
    stop_requested: AtomicBool,
    started_at: std::sync::Mutex<Option<Instant>>,
    cpu_sample: std::sync::Mutex<Option<(Instant, u64)>>,
    stats: std::sync::Mutex<Stats>,
    /// Zuletzt gemessene Plattenbelegung (Bytes) und Zeitpunkt der Messung.
    disk_used: std::sync::atomic::AtomicU64,
    disk_measured: std::sync::Mutex<Option<Instant>>,
    /// Seit der letzten Messung wurde geschrieben (Dateimanager, SFTP, Entpacken).
    disk_touched: std::sync::atomic::AtomicBool,
    /// Nur eine Messung je Server gleichzeitig (parallele SFTP-Uploads warten auf deren Ergebnis).
    disk_measuring: tokio::sync::Mutex<()>,
    /// Nächster Start mit erzwungenem Update.
    force_update: AtomicBool,
    /// Kill kam, während der Server noch hochfährt (Image laden, Update) – Start dann abbrechen.
    kill_pending: AtomicBool,
    /// Update vor dem Start läuft (Zustand „Installing“, darf per Kill abgebrochen werden).
    updating: AtomicBool,
    /// Letztes Ende des Servers: (Zeitpunkt, crash | selfstop | stopped) – für Benachrichtigungen im Panel.
    pub(crate) last_exit: std::sync::Mutex<Option<(i64, &'static str)>>,
    /// Ergebnisse von Installation und Start – das Panel zählt sie pro Gem (Gem-Gesundheit).
    pub(crate) health: std::sync::Mutex<Health>,
    /// Letzte erfolgreiche Update-Prüfung des Images (AUTO_UPDATE=1, z. B. SteamCMD) und ob der
    /// laufende Start eine war. Schneller Neustart danach überspringt die Prüfung.
    update_checked_at: std::sync::Mutex<Option<Instant>>,
    update_check_running: AtomicBool,
}

/// Letzte Installation / letzter Start: (Zeitpunkt, geklappt). `starting_since`: Start läuft,
/// „bereit“ noch nicht erreicht (bleibt das lange so, passt meist die Bereit-Meldung des Gems nicht mehr).
#[derive(Default, Clone, Copy)]
pub(crate) struct Health {
    pub install: Option<(i64, bool)>,
    pub start: Option<(i64, bool)>,
    pub starting_since: Option<i64>,
}

/// So lange gilt eine Update-Prüfung beim Start (SteamCMD) als frisch.
const UPDATE_CHECK_FRESH: Duration = Duration::from_secs(15 * 60);

impl Server {
    fn new(spec: ServerSpec) -> Arc<Self> {
        Arc::new(Self {
            id: spec.id,
            spec: RwLock::new(spec),
            state: watch::channel(State::Offline).0,
            events: broadcast::channel(512).0,
            history: Default::default(),
            shim: Mutex::new(None),
            power: Mutex::new(()),
            stop_requested: AtomicBool::new(false),
            started_at: Default::default(),
            cpu_sample: Default::default(),
            stats: Default::default(),
            disk_used: Default::default(),
            disk_measured: Default::default(),
            disk_touched: Default::default(),
            disk_measuring: Default::default(),
            force_update: AtomicBool::new(false),
            kill_pending: AtomicBool::new(false),
            updating: AtomicBool::new(false),
            last_exit: std::sync::Mutex::new(None),
            health: Default::default(),
            update_checked_at: Default::default(),
            update_check_running: AtomicBool::new(false),
        })
    }

    pub fn disk_used(&self) -> u64 {
        self.disk_used.load(Ordering::Relaxed)
    }

    pub(crate) fn container_id_pub(&self) -> String {
        self.container_id()
    }

    pub(crate) async fn replace_spec(&self, spec: ServerSpec) {
        // Neues Gem/Image/Variablen: beim nächsten Start wieder normal auf Updates prüfen.
        *self.update_checked_at.lock().unwrap() = None;
        *self.spec.write().await = spec;
    }

    fn container_id(&self) -> String {
        self.id.simple().to_string()
    }

    pub fn state(&self) -> State {
        *self.state.borrow()
    }

    pub(crate) fn set_state(&self, s: State) {
        // Bis „bereit“ gekommen: die Update-Prüfung beim Start hat geklappt.
        if s == State::Running && self.update_check_running.swap(false, Ordering::SeqCst) {
            *self.update_checked_at.lock().unwrap() = Some(Instant::now());
        }
        if s == State::Running {
            self.mark_ready();
        }
        if matches!(s, State::Offline | State::Installing) {
            self.update_check_running.store(false, Ordering::SeqCst);
        }
        if self.state.send_replace(s) != s {
            let _ = self.events.send(Event::Status(s));
        }
    }

    /// Starting → Running, aber nur, wenn der Server noch startet – ohne Wettlauf mit einem
    /// gleichzeitigen Absturz oder Stopp (dann bleibt der neue Zustand stehen).
    pub(crate) fn promote_running(&self) -> bool {
        let changed = self.state.send_if_modified(|s| {
            let starting = *s == State::Starting;
            if starting {
                *s = State::Running;
            }
            starting
        });
        if changed {
            self.mark_ready();
            if self.update_check_running.swap(false, Ordering::SeqCst) {
                *self.update_checked_at.lock().unwrap() = Some(Instant::now());
            }
            let _ = self.events.send(Event::Status(State::Running));
        }
        changed
    }

    fn mark_ready(&self) {
        let mut h = self.health.lock().unwrap();
        if h.starting_since.take().is_some() {
            h.start = Some((chrono::Utc::now().timestamp(), true));
        }
    }

    /// Start ohne „bereit“ zu Ende (Fehler oder Beenden ohne Stopp-Befehl) = fehlgeschlagener Start.
    fn mark_start_end(&self, failed: bool) {
        let mut h = self.health.lock().unwrap();
        if h.starting_since.take().is_some() && failed {
            h.start = Some((chrono::Utc::now().timestamp(), false));
        }
    }

    pub(crate) fn health(&self) -> Health {
        *self.health.lock().unwrap()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn history(&self) -> Vec<String> {
        self.history.lock().unwrap().to_vec()
    }

    pub fn stats(&self) -> Stats {
        self.stats.lock().unwrap().clone()
    }

    pub async fn spec(&self) -> ServerSpec {
        self.spec.read().await.clone()
    }

    /// Lesezugriff auf die Spezifikation ohne sie zu kopieren (Template, Skripte, Variablen …).
    pub async fn with_spec<R>(&self, f: impl FnOnce(&ServerSpec) -> R) -> R {
        let spec = self.spec.read().await;
        f(&spec)
    }

    fn push_line(&self, line: String) {
        {
            self.history.lock().unwrap().push(line.clone());
        }
        let _ = self.events.send(Event::Console(line));
    }

    /// Verarbeitet eine Konsolenzeile: Verlauf + "Server bereit"-Erkennung.
    fn on_line(&self, line: String, markers: &[String]) {
        if self.state() == State::Starting && !is_startup_echo(&line) && markers.iter().any(|m| line.contains(m.as_str())) {
            self.promote_running();
        }
        // Spiele dürfen keine „Systemmeldungen“ vortäuschen (z. B. gefälschte Login-Aufforderungen):
        // Zeilen mit dem Daemon-Präfix bekommen ein unsichtbares Zeichen davor und werden normal angezeigt.
        if line.starts_with("[NexoraGamePanel]") || line.starts_with("[NexoForge]") {
            self.push_line(format!("\u{200B}{line}"));
            return;
        }
        self.push_line(line);
    }

    pub(crate) fn daemon_msg(&self, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::info!(server = %self.id, "{msg}");
        self.push_line(format!("[NexoraGamePanel] {msg}"));
        let _ = self.events.send(Event::Daemon(msg));
    }

    async fn wait_offline(&self, timeout: Duration) -> bool {
        let mut rx = self.state.subscribe();
        tokio::time::timeout(timeout, async {
            while *rx.borrow_and_update() != State::Offline {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await
        .is_ok()
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateServer {
    #[serde(default)]
    pub id: Option<Uuid>,
    pub name: String,
    /// NexoraGamePanel-Vorlage oder Pterodactyl-/Pelican-Egg (JSON).
    pub template: serde_json::Value,
    /// Optional: gewähltes Image, sonst das erste der Vorlage.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub limits: Limits,
    pub allocation: Allocation,
    #[serde(default = "yes")]
    pub install: bool,
    #[serde(default)]
    pub sleep: Option<crate::sleep::SleepSpec>,
    /// Umzug von einem anderen Node: Dateien kommen per Archiv, keine Installation nötig.
    #[serde(default)]
    pub installed: bool,
    /// Auto-Update-Schalter für Gems ohne `AUTO_UPDATE`-Variable (siehe `ServerSpec::auto_update`).
    #[serde(default)]
    pub auto_update: Option<bool>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct UpdateServer {
    pub name: Option<String>,
    pub env: Option<BTreeMap<String, String>>,
    pub image: Option<String>,
    pub limits: Option<Limits>,
    /// Neue Fassung des Gems (im Panel bearbeitet) – gilt ab dem nächsten Start bzw. der nächsten Installation.
    #[serde(default)]
    pub template: Option<nexo_common::template::Template>,
    /// Schlafmodus: Objekt = an, `null` = aus, fehlt = unverändert.
    #[serde(default)]
    pub sleep: Option<serde_json::Value>,
    /// Ports (Haupt- und Zusatzports) – gelten ab dem nächsten Start.
    #[serde(default)]
    pub allocation: Option<Allocation>,
    /// Auto-Update-Schalter für Gems ohne `AUTO_UPDATE`-Variable – fehlt = unverändert.
    #[serde(default)]
    pub auto_update: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Start,
    Stop,
    Restart,
    Kill,
    /// Neustart mit Update der Spieldateien (falls das Egg/Image das unterstützt).
    Update,
}

/// Gem-Eigenschaft für eine grafische Oberfläche im Browser (VNC im Container).
pub const DESKTOP_FEATURE: &str = "desktop";
/// VNC-Port im Container (nur im Container-Netz, nie nach außen weitergeleitet).
pub const DESKTOP_PORT: u16 = 5900;

pub struct Manager {
    pub cfg: NodeConfig,
    images: ImageStore,
    rt: Runtime,
    net: Network,
    shim_dir: PathBuf,
    servers: RwLock<HashMap<Uuid, Arc<Server>>>,
    pub apparmor: bool,
    /// Projekt-Quotas des Dateisystems aktiv (harte Plattengrenze durch den Kernel).
    pub quota_kernel: bool,
    /// Zuletzt vergebene Server-UID (gespeichert – UIDs gelöschter Server werden nie neu vergeben).
    last_uid: std::sync::atomic::AtomicU32,
    /// Server, für die gerade ein Backup oder eine Wiederherstellung läuft.
    pub(crate) backup_busy: std::sync::Mutex<std::collections::HashSet<Uuid>>,
    /// Backups, die gerade in den externen Speicher hochgeladen werden.
    pub(crate) uploading: std::sync::Mutex<std::collections::HashSet<Uuid>>,
    /// Weck-Listener schlafender Server.
    pub(crate) sleepers: std::sync::Mutex<HashMap<Uuid, tokio::task::JoinHandle<()>>>,
    /// Rückkanal zum Panel (z. B. Steam-Download-Konto des Hosters für Installationen).
    pub(crate) panel: std::sync::OnceLock<Arc<crate::panel_link::PanelClient>>,
}

const MIB: u64 = 1024 * 1024;

/// Gem sieht eine Steam-Anmeldung vor, die nicht vom Kunden kommen muss (normale Variablen
/// `STEAM_USER`/`STEAM_PASS`, keine Lizenz), und der Kunde hat kein eigenes Konto eingetragen.
fn hoster_steam_wanted(spec: &ServerSpec) -> bool {
    let has = |name: &str| spec.template.variables.iter().any(|v| v.env == name && !v.license);
    has("STEAM_USER")
        && has("STEAM_PASS")
        && spec
            .env
            .get("STEAM_USER")
            .is_none_or(|u| u.trim().is_empty() || u.trim().eq_ignore_ascii_case("anonymous"))
}

fn valid_env_key(k: &str) -> bool {
    nexo_common::template::env_key_allowed(k)
}

impl Manager {
    pub async fn new(cfg: NodeConfig) -> Result<Arc<Self>> {
        // Strikte Rechte: Ein (hypothetisch) ausgebrochener Gameserver-Prozess darf weder
        // Konfigurationen (Startvariablen, Installationslogs) anderer Server lesen noch
        // die Liste der Server-Ordner sehen. 0711 = nur durchgehen, nicht auflisten.
        use std::os::unix::fs::PermissionsExt;
        for (d, mode) in [
            ("", 0o711),
            ("servers", 0o700),
            ("volumes", 0o711),
            ("images", 0o700),
        ] {
            let p = cfg.data_root.join(d);
            std::fs::create_dir_all(&p)?;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))?;
        }
        if let Ok(entries) = std::fs::read_dir(cfg.data_root.join("servers")) {
            for e in entries.flatten() {
                let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o700));
                let _ = std::fs::set_permissions(
                    e.path().join("spec.json"),
                    std::fs::Permissions::from_mode(0o600),
                );
            }
        }
        let images = ImageStore::new(cfg.data_root.join("images"))?;
        let apparmor = match crate::apparmor::install() {
            Ok(()) => {
                tracing::info!("AppArmor-Profil {} aktiv", crate::apparmor::PROFILE);
                Some(crate::apparmor::PROFILE.to_string())
            }
            Err(e) => {
                tracing::warn!("AppArmor nicht verfügbar ({e:#}) – Container laufen ohne MAC-Profil (seccomp/Namespaces bleiben aktiv)");
                None
            }
        };
        let apparmor_active = apparmor.is_some();
        let rt = Runtime::new(cfg.crun.clone(), PathBuf::from(RUN_ROOT), apparmor)?;
        let net = Network::init(cfg.network_mode, &cfg.bridge_subnet, &cfg.data_root).await?;

        let freed = crate::backup::remove_stale_parts(&cfg.data_root.join("servers"));
        if freed > 0 {
            tracing::info!("{} MB halbfertige Archive entfernt", freed >> 20);
        }
        // Server laden; Server ohne eigene UID (ältere Version) bekommen jetzt eine.
        let mut specs = Vec::new();
        for entry in std::fs::read_dir(cfg.data_root.join("servers"))?.flatten() {
            let path = entry.path().join("spec.json");
            match std::fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|b| Ok(serde_json::from_slice::<ServerSpec>(&b)?))
            {
                Ok(spec) => specs.push(spec),
                Err(e) => tracing::error!("{}: {e:#}", path.display()),
            }
        }
        let mut next_uid = specs
            .iter()
            .map(|s| s.uid)
            .max()
            .unwrap_or(0)
            .max(cfg.uid_base - 1)
            + 1;
        let mut servers = HashMap::new();
        let quota_kernel = crate::quota::kernel_available(&cfg.data_root.join("volumes"));
        if quota_kernel {
            tracing::info!("Projekt-Quotas aktiv – Plattenplatz wird vom Kernel hart begrenzt");
        } else {
            tracing::info!("Keine Projekt-Quotas auf dem Dateisystem – Plattenplatz wird gemessen und vom Daemon durchgesetzt");
        }
        let stored_uid: u32 = std::fs::read_to_string(cfg.data_root.join("last_uid"))
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        let last_uid = std::sync::atomic::AtomicU32::new(stored_uid.max(next_uid - 1));
        let mgr_tmp = Self {
            cfg,
            images,
            rt,
            net,
            shim_dir: PathBuf::from(SHIM_DIR),
            servers: RwLock::new(HashMap::new()),
            apparmor: apparmor_active,
            quota_kernel,
            last_uid,
            backup_busy: Default::default(),
            uploading: Default::default(),
            sleepers: Default::default(),
            panel: Default::default(),
        };
        for mut spec in specs {
            if spec.uid < mgr_tmp.cfg.uid_base {
                spec.uid = next_uid;
                next_uid += 1;
                let vol = mgr_tmp.volume_dir(spec.id);
                let uid = spec.uid;
                tokio::task::spawn_blocking(move || chown_tree(&vol, uid, uid)).await??;
                mgr_tmp.save(&spec).await?;
                tracing::info!(server = %spec.id, uid, "eigene UID zugewiesen");
            }
            servers.insert(spec.id, Server::new(spec));
        }
        tracing::info!("{} Server geladen", servers.len());
        *mgr_tmp.servers.write().await = servers;
        // Auch UIDs, die eben an ältere Server vergeben wurden, zählen als benutzt.
        mgr_tmp.last_uid.fetch_max(next_uid - 1, Ordering::SeqCst);

        let mgr = Arc::new(mgr_tmp);
        mgr.recover().await;
        // Schlafende Server lauschen nach einem Neustart des Nodes wieder auf ihrem Port.
        for server in mgr.list().await {
            if server.with_spec(|s| s.sleeping && s.sleep.is_some()).await
                && server.state() == State::Offline
            {
                mgr.spawn_listener(server);
            }
        }
        tokio::spawn(crate::sleep::sleep_loop(mgr.clone()));
        for server in mgr.list().await {
            let spec = server.spec().await;
            mgr.apply_quota(&spec).await;
        }
        tokio::spawn(stats_loop(mgr.clone()));
        tokio::spawn(disk_loop(mgr.clone()));
        tokio::spawn(image_gc_loop(mgr.clone()));
        Ok(mgr)
    }

    pub(crate) fn server_dir(&self, id: Uuid) -> PathBuf {
        self.cfg.data_root.join("servers").join(id.to_string())
    }

    pub(crate) fn volume_dir(&self, id: Uuid) -> PathBuf {
        self.cfg.data_root.join("volumes").join(id.to_string())
    }

    /// Projekt-ID + Grenze setzen (nur mit Kernel-Quotas).
    async fn apply_quota(&self, spec: &ServerSpec) {
        if !self.quota_kernel {
            return;
        }
        let (vol, uid, limit, id) = (
            self.volume_dir(spec.id),
            spec.uid,
            spec.limits.disk_mb * MIB,
            spec.id,
        );
        let res = tokio::task::spawn_blocking(move || {
            crate::quota::assign(&vol, uid)?;
            crate::quota::set_limit(&vol, uid, limit)
        })
        .await;
        if let Ok(Err(e)) | Err(e) = res.map_err(anyhow::Error::from) {
            tracing::error!(server = %id, "Plattenquota setzen: {e:#}");
        }
    }

    /// Aktuelle Belegung messen (Kernel-Quota oder Zählen) und merken.
    pub async fn measure_disk(&self, server: &Arc<Server>) -> u64 {
        let started = Instant::now();
        let _one = server.disk_measuring.lock().await;
        // Hat eine andere Messung inzwischen fertig gemessen, deren Ergebnis nehmen.
        if server.disk_measured.lock().unwrap().is_some_and(|t| t > started) {
            return server.disk_used.load(Ordering::Relaxed);
        }
        let (vol, uid, limit) = {
            let spec = server.spec.read().await;
            (self.volume_dir(spec.id), spec.uid, spec.limits.disk_mb * MIB)
        };
        let kernel = self.quota_kernel;
        let used = tokio::task::spawn_blocking(move || {
            if kernel {
                crate::quota::kernel_usage(&vol, uid)
            } else {
                crate::quota::measure(&vol)
            }
        })
        .await;
        match used {
            Ok(Ok(u)) => {
                server.disk_touched.store(false, Ordering::Relaxed);
                server.disk_used.store(u, Ordering::Relaxed);
                *server.disk_measured.lock().unwrap() = Some(Instant::now());
            }
            // Nicht messbar, weil zu tief verschachtelt: als voll werten (sonst unbegrenzter Platz).
            Ok(Err(e)) if e.to_string() == crate::quota::TOO_DEEP && limit > 0 => {
                server.daemon_msg(format!(
                    "Ordner sind tiefer als {} Ebenen verschachtelt – der Speicherplatz kann nicht gemessen werden, bitte aufräumen",
                    crate::quota::MAX_DEPTH
                ));
                server.disk_used.store(limit + 1, Ordering::Relaxed);
                *server.disk_measured.lock().unwrap() = Some(Instant::now());
            }
            _ => {}
        }
        server.disk_used.load(Ordering::Relaxed)
    }

    /// Ist Platz für `extra` weitere Bytes? Der Daemon schreibt als root und würde Kernel-Quotas
    /// umgehen – Dateimanager und SFTP prüfen deshalb immer hier.
    pub async fn check_space(&self, id: Uuid, extra: u64) -> Result<()> {
        let Some(server) = self.get(id).await else {
            return Ok(());
        };
        let limit = server.spec.read().await.limits.disk_mb * MIB;
        if limit == 0 {
            return Ok(());
        }
        let mut used = server.disk_used.load(Ordering::Relaxed);
        // Wirkt es voll, aber die Messung ist älter als ein paar Sekunden (z. B. wurde inzwischen
        // gelöscht), erst neu messen.
        let stale = server
            .disk_measured
            .lock()
            .unwrap()
            .is_none_or(|t| t.elapsed() > Duration::from_secs(5));
        if used.saturating_add(extra.max(1)) > limit && stale {
            used = self.measure_disk(&server).await;
        }
        if used.saturating_add(extra.max(1)) > limit {
            bail!(
                "Speicherplatz voll ({} von {} MB belegt) – bitte Dateien löschen",
                used / MIB,
                limit / MIB
            );
        }
        server.disk_used.fetch_add(extra, Ordering::Relaxed);
        server.disk_touched.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Wie viele Bytes ein Server noch schreiben darf (Packen/Entpacken): Rest bis zum
    /// Speicherlimit und höchstens der freie Platz der Node minus 1 GiB Reserve fürs System.
    pub async fn space_budget(&self, id: Uuid) -> Result<u64> {
        let server = self.get(id).await.context("Server nicht gefunden")?;
        let free = crate::backup::free_space(&self.volume_dir(id))
            .unwrap_or(0)
            .saturating_sub(1024 * MIB);
        let limit = server.spec.read().await.limits.disk_mb * MIB;
        if limit == 0 {
            return Ok(free);
        }
        let used = self.measure_disk(&server).await;
        Ok(limit.saturating_sub(used).min(free))
    }

    /// Nach Packen/Entpacken: neu belegten Platz sofort anrechnen (bis zur nächsten Messung).
    pub async fn add_disk_used(&self, id: Uuid, bytes: u64) {
        if let Some(server) = self.get(id).await {
            server.disk_used.fetch_add(bytes, Ordering::Relaxed);
            server.disk_touched.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn safe_root(&self, spec: &ServerSpec) -> SafeRoot {
        SafeRoot::new(self.volume_dir(spec.id), spec.uid, spec.uid)
    }

    /// Dateizugriff (API/SFTP) – während einer Installation gesperrt, damit niemand dem
    /// Installer (root) Dateien unterschieben oder austauschen kann.
    pub async fn files(&self, id: Uuid) -> Option<SafeRoot> {
        let server = self.get(id).await?;
        if server.state() == State::Installing {
            return None;
        }
        let spec = server.spec.read().await;
        Some(self.safe_root(&spec))
    }

    pub fn network_mode(&self) -> NetworkMode {
        self.net.mode()
    }

    pub fn ipv6_enabled(&self) -> bool {
        self.net.ipv6_enabled()
    }

    /// Merken, was das Panel auf diesem Node vorrätig haben will – das Aufräumen lässt diese stehen.
    pub fn set_wanted_images(&self, images: &[String]) {
        if let Ok(raw) = serde_json::to_vec(images) {
            let _ = std::fs::write(self.cfg.data_root.join("prefetch.json"), raw);
        }
    }

    /// Unbenutzte Images löschen (siehe `ImageStore::gc`).
    pub async fn image_gc(&self, grace: Duration) -> Result<(usize, u64)> {
        let mut keep: Vec<String> = std::fs::read(self.cfg.data_root.join("prefetch.json"))
            .ok()
            .and_then(|r| serde_json::from_slice(&r).ok())
            .unwrap_or_default();
        for server in self.list().await {
            let spec = server.spec().await;
            keep.push(spec.image.clone());
            if let Some(i) = &spec.template.install {
                keep.push(i.image.clone());
            }
        }
        self.images.gc(&keep, grace).await
    }

    pub async fn set_ipv6(&self, on: bool) -> Result<()> {
        self.net.set_ipv6(on).await
    }

    /// Images der Gems im Hintergrund vorab laden (eins nach dem anderen), damit der erste Start
    /// eines Spiels auf diesem Node nicht minutenlang auf den Download wartet. Bereits vorhandene
    /// Images kosten nichts. Läuft schon ein Vorladen, wird die neue Liste danach abgearbeitet.
    pub fn prefetch_images(self: &Arc<Self>, images: Vec<String>) -> usize {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        static QUEUE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let n = {
            let mut q = QUEUE.lock().unwrap();
            for i in images {
                if crate::image::ImageRef::parse(&i).is_ok() && !q.contains(&i) && q.len() < 100 {
                    q.push(i);
                }
            }
            q.len()
        };
        if RUNNING.swap(true, Ordering::SeqCst) {
            return n;
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            loop {
                let next = QUEUE.lock().unwrap().pop();
                let Some(image) = next else { break };
                let t = Instant::now();
                match mgr.images.ensure(&image).await {
                    Ok(_) if t.elapsed() > Duration::from_secs(2) => {
                        tracing::info!(image, secs = t.elapsed().as_secs(), "Image vorab geladen")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(image, "Image vorab laden: {e:#}"),
                }
            }
            RUNNING.store(false, Ordering::SeqCst);
            // Zwischen „leer“ und „fertig“ kann noch etwas angekommen sein.
            if !QUEUE.lock().unwrap().is_empty() {
                mgr.prefetch_images(Vec::new());
            }
        });
        n
    }

    /// Internes Netz der Gameserver als MySQL-Host-Muster (siehe `Network::mysql_internal_host`).
    pub fn mysql_internal_host(&self) -> Option<String> {
        self.net.mysql_internal_host()
    }

    /// Firewall an den Stand der Node-MariaDB anpassen (Port 3306 für Gameserver).
    pub async fn refresh_database(&self) -> Result<()> {
        self.net.refresh_database().await
    }

    pub async fn get(&self, id: Uuid) -> Option<Arc<Server>> {
        self.servers.read().await.get(&id).cloned()
    }

    pub async fn list(&self) -> Vec<Arc<Server>> {
        self.servers.read().await.values().cloned().collect()
    }

    pub(crate) async fn save_spec(&self, spec: &ServerSpec) -> Result<()> {
        self.save(spec).await
    }

    pub(crate) fn net_lease(&self, cid: &str) -> Option<crate::net::Lease> {
        self.net.lease(cid)
    }

    async fn save(&self, spec: &ServerSpec) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.server_dir(spec.id);
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).await?;
        let tmp = dir.join("spec.json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(spec)?).await?;
        tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await?;
        tokio::fs::rename(&tmp, dir.join("spec.json")).await?;
        Ok(())
    }

    pub async fn create(self: &Arc<Self>, req: CreateServer) -> Result<Arc<Server>> {
        let template = Template::from_egg_or_template(&req.template)?;
        let image = match req.image {
            Some(img) => img,
            None => template
                .images
                .first()
                .map(|i| i.image.clone())
                .ok_or_else(|| anyhow!("Vorlage ohne Image"))?,
        };
        crate::image::ImageRef::parse(&image)?;

        let mut env = BTreeMap::new();
        for v in &template.variables {
            env.insert(v.env.clone(), v.default.clone());
        }
        for (k, v) in req.env {
            if !valid_env_key(&k) || v.contains('\0') {
                bail!("ungültige Variable {k:?}");
            }
            env.insert(k, v);
        }

        let id = req.id.unwrap_or_else(Uuid::new_v4);
        // Schreib-Lock über Prüfung, UID-Vergabe und Einfügen hält beides konsistent.
        let mut servers = self.servers.write().await;
        if servers.contains_key(&id) {
            bail!("Server {id} existiert bereits");
        }
        let uid = self.last_uid.fetch_add(1, Ordering::SeqCst) + 1;
        std::fs::write(self.cfg.data_root.join("last_uid"), uid.to_string())?;
        let spec = ServerSpec {
            id,
            name: req.name,
            template,
            image,
            env,
            limits: req.limits,
            allocation: req.allocation,
            installed: req.installed && !req.install,
            uid,
            sleep: req.sleep.filter(|s| s.validate().is_ok()),
            sleeping: false,
            auto_update: req.auto_update,
            install_waiting: false,
        };

        let vol = self.volume_dir(id);
        tokio::fs::create_dir_all(&vol).await?;
        std::os::unix::fs::chown(&vol, Some(uid), Some(uid))?;
        tokio::fs::set_permissions(&vol, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .await?;
        self.save(&spec).await?;
        self.apply_quota(&spec).await;

        let server = Server::new(spec);
        servers.insert(id, server.clone());
        drop(servers);
        if req.install {
            self.spawn_install(server.clone());
        }
        Ok(server)
    }

    /// Ändert Variablen, Image oder Limits; wirkt beim nächsten Start.
    pub async fn update(self: &Arc<Self>, id: Uuid, patch: UpdateServer) -> Result<()> {
        let server = self
            .get(id)
            .await
            .ok_or_else(|| anyhow!("Server nicht gefunden"))?;
        let mut spec = server.spec().await;
        if let Some(env) = patch.env {
            for (k, v) in &env {
                if !valid_env_key(k) || v.contains('\0') {
                    bail!("ungültige Variable {k:?}");
                }
            }
            // Früher stand der Schalter auch bei Gems ohne diese Variable in den Variablen. Fällt er
            // dort weg (Panel räumt auf), seine Stellung als interne Einstellung übernehmen.
            if spec.auto_update.is_none() && !spec.template.defines_auto_update() && !env.contains_key("AUTO_UPDATE") {
                if let Some(old) = spec.env.get("AUTO_UPDATE") {
                    let old = old.trim();
                    spec.auto_update = Some(old != "0" && !old.eq_ignore_ascii_case("false"));
                }
            }
            spec.env = env;
        }
        if let Some(on) = patch.auto_update {
            spec.auto_update = Some(on);
        }
        if let Some(image) = patch.image {
            crate::image::ImageRef::parse(&image)?;
            spec.image = image;
        }
        if let Some(template) = patch.template {
            template
                .validate()
                .map_err(|e| anyhow!("Gem ungültig: {e}"))?;
            spec.template = template;
        }
        let mut live_limits = None;
        if let Some(limits) = patch.limits {
            if limits.cpuset.as_deref().is_some_and(|c| {
                c.is_empty()
                    || c.len() > 64
                    || !c
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b == b',' || b == b'-')
            }) {
                bail!("ungültiges cpuset");
            }
            if limits.memory_mb > 0 && limits.memory_mb < 64 {
                bail!("mindestens 64 MB Arbeitsspeicher");
            }
            if limits.limits_differ(&spec.limits) {
                live_limits = Some(limits.clone());
            }
            spec.limits = limits;
        }
        if let Some(name) = patch.name {
            spec.name = name;
        }
        if let Some(a) = patch.allocation {
            if a.port == 0 || a.additional_ports.len() > 64 || a.additional_ports.contains(&0) || a.ip.parse::<std::net::IpAddr>().is_err() {
                bail!("ungültige Ports");
            }
            spec.allocation = a;
        }
        let mut wake = false;
        if let Some(v) = patch.sleep {
            if v.is_null() {
                wake = spec.sleeping;
                spec.sleep = None;
                spec.sleeping = false;
            } else {
                let sl: crate::sleep::SleepSpec = serde_json::from_value(v)?;
                sl.validate()?;
                spec.sleep = Some(sl);
            }
        }
        // Wartende Installation: alle dafür nötigen Lizenzen sind jetzt eingetragen → los.
        let start_install = spec.install_waiting && spec.template.missing_install_licenses(&spec.env).is_empty();
        self.save(&spec).await?;
        self.apply_quota(&spec).await;
        // Geänderte Variablen/Gem: beim nächsten Start wieder normal auf Updates prüfen.
        *server.update_checked_at.lock().unwrap() = None;
        *server.spec.write().await = spec;
        self.measure_disk(&server).await;
        // Laufender Server: neue Grenzen sofort wirksam, ohne Neustart (Up-/Downgrade).
        if let Some(l) = live_limits {
            if matches!(
                server.state(),
                State::Starting | State::Running | State::Stopping
            ) {
                self.rt.update_resources(&server.container_id(), &l).await?;
                let mem = if l.memory_mb > 0 {
                    format!("{} MB RAM", l.memory_mb)
                } else {
                    "RAM unbegrenzt".into()
                };
                let cpu = if l.cpu_percent > 0 {
                    format!("{} % CPU", l.cpu_percent)
                } else {
                    "CPU unbegrenzt".into()
                };
                let disk = if l.disk_mb > 0 {
                    format!("{} MB Speicher", l.disk_mb)
                } else {
                    "Speicher unbegrenzt".into()
                };
                server.daemon_msg(format!(
                    "Ressourcen geändert (ohne Neustart): {mem}, {cpu}, {disk}"
                ));
            }
        }
        if start_install {
            server.daemon_msg("Lizenz eingetragen – Installation startet");
            self.spawn_install(server.clone());
        }
        // Schlafmodus ausgeschaltet, während der Server schlief: aufwecken.
        if wake {
            self.wake_cancel(&server).await;
            let (mgr, sv) = (self.clone(), server.clone());
            tokio::spawn(async move {
                let _ = mgr.power(sv, PowerAction::Start).await;
            });
        }
        Ok(())
    }

    /// Ports, die der Node selbst braucht: SSH, Node-API, SFTP, MariaDB. Eine Weiterleitung auf
    /// einen Gameserver würde diese Dienste von außen unerreichbar machen.
    pub fn reserved_ports(&self) -> Vec<u16> {
        let port_of = |a: &str| a.rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
        let mut out = vec![22, 3306];
        out.extend(port_of(&self.cfg.bind));
        if self.cfg.sftp_bind != "off" {
            out.extend(port_of(&self.cfg.sftp_bind));
        }
        out
    }

    pub async fn delete(&self, id: Uuid) -> Result<()> {
        let server = self
            .get(id)
            .await
            .ok_or_else(|| anyhow!("Server nicht gefunden"))?;
        let _lock = server.power.lock().await;
        self.wake_cancel(&server).await;
        if server.state() != State::Offline {
            bail!("Server muss zum Löschen offline sein");
        }
        // Erst die Dateien, dann der Eintrag: scheitert das Löschen, bleibt der Server bekannt und
        // das Panel versucht es später erneut (statt unsichtbare Reste zu hinterlassen). Die
        // Kundendateien zuerst, `spec.json` zuletzt – so findet auch ein Neustart dazwischen alles.
        // `remove_dir_all` folgt keinen Symlinks (sicher bei Links, die der Gameserver angelegt hat).
        for dir in [self.volume_dir(id), self.server_dir(id)] {
            match tokio::fs::remove_dir_all(&dir).await {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => bail!("{} löschen: {e}", dir.display()),
            }
        }
        let uid = server.spec.read().await.uid;
        self.servers.write().await.remove(&id);
        // Kernel-Quota der (nicht wiederverwendeten) Projekt-ID zurücksetzen.
        if self.quota_kernel {
            let vols = self.cfg.data_root.join("volumes");
            let _ = tokio::task::spawn_blocking(move || crate::quota::set_limit(&vols, uid, 0)).await;
        }
        Ok(())
    }

    /// Reste ohne Server entfernen: Ordner in `volumes/` bzw. `servers/`, zu denen kein Server
    /// gehört (z. B. nach einem abgebrochenen Löschen). Sicherheitsnetz: nur Ordner, die älter als
    /// 48 Stunden sind (laufende Umzüge/Neuanlagen), und nie, wenn noch eine `spec.json` existiert
    /// (ein Server, dessen Beschreibung sich nicht laden ließ, wird nicht angetastet).
    pub async fn sweep_strays(&self) -> u64 {
        let known: std::collections::HashSet<Uuid> = self.servers.read().await.keys().copied().collect();
        let root = self.cfg.data_root.clone();
        tokio::task::spawn_blocking(move || sweep_dirs(&root, &known, Duration::from_secs(48 * 3600)))
            .await
            .unwrap_or(0)
    }

    pub fn spawn_install(self: &Arc<Self>, server: Arc<Server>) {
        self.spawn_install_with_backup(server, None, false);
    }

    /// Neuinstallation; mit `backup` wird vorher ein Backup erstellt (bricht bei Fehler ab).
    pub fn spawn_install_with_backup(
        self: &Arc<Self>,
        server: Arc<Server>,
        backup: Option<Uuid>,
        wipe: bool,
    ) {
        let mgr = self.clone();
        tokio::spawn(async move {
            let _lock = server.power.lock().await;
            if server.state() != State::Offline {
                server.daemon_msg("Installation nicht möglich: Server läuft");
                return;
            }
            server.set_state(State::Installing);
            if let Some(bid) = backup {
                server.daemon_msg("Erstelle Backup vor der Installation …");
                if let Err(e) = mgr.backup_now(&server, bid).await {
                    server.daemon_msg(format!("Backup fehlgeschlagen – Installation abgebrochen, Dateien wurden nicht verändert ({e:#})"));
                    server.set_state(State::Offline);
                    return;
                }
                server.daemon_msg("Backup erstellt");
            }
            // Spielwechsel mit „alles löschen“: Serverordner leeren (ohne Symlinks zu folgen).
            if wipe {
                let root = mgr.safe_root(&server.spec().await);
                let res = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    for e in root.list("")? {
                        root.delete(&e.name)?;
                    }
                    Ok(())
                })
                .await;
                match res.map_err(anyhow::Error::from).and_then(|r| r) {
                    Ok(()) => server.daemon_msg("Alte Dateien gelöscht"),
                    Err(e) => {
                        server.daemon_msg(format!("Alte Dateien konnten nicht vollständig gelöscht werden – Installation abgebrochen ({e:#})"));
                        server.set_state(State::Offline);
                        return;
                    }
                }
            }
            if mgr.defer_install(&server).await {
                server.set_state(State::Offline);
                return;
            }
            let ok = match mgr.run_install(&server).await {
                Ok(()) => {
                    server.daemon_msg("Installation abgeschlossen");
                    true
                }
                Err(e) => {
                    server.daemon_msg(format!("Installation fehlgeschlagen: {e:#}"));
                    false
                }
            };
            // Abbruch per Kill ist kein Fehler des Gems.
            if ok || !server.stop_requested.load(Ordering::SeqCst) {
                server.health.lock().unwrap().install = Some((chrono::Utc::now().timestamp(), ok));
            }
            server.set_state(State::Offline);
        });
    }

    /// IP, an die der Gameserver selbst bindet: im eigenen Netz immer 0.0.0.0.
    fn bind_ip(&self, spec: &ServerSpec) -> String {
        match self.net.mode() {
            NetworkMode::Bridge => "0.0.0.0".into(),
            NetworkMode::Host => spec.allocation.ip.clone(),
        }
    }

    fn base_env(&self, spec: &ServerSpec) -> BTreeMap<String, String> {
        let mut env = spec.env.clone();
        // Interner Auto-Update-Schalter: Images mit eigenem Update (z. B. SteamCMD-Yolks) lesen
        // AUTO_UPDATE aus der Umgebung – nur zur Laufzeit, nicht in den Variablen.
        if let (false, Some(on)) = (spec.template.defines_auto_update(), spec.auto_update) {
            env.insert("AUTO_UPDATE".into(), if on { "1" } else { "0" }.into());
        }
        env.insert("SERVER_MEMORY".into(), spec.limits.memory_mb.to_string());
        env.insert("SERVER_IP".into(), self.bind_ip(spec));
        env.insert("SERVER_PORT".into(), spec.allocation.port.to_string());
        env.insert("P_SERVER_UUID".into(), spec.id.to_string());
        env.insert("P_SERVER_LOCATION".into(), "nexoforge".into());
        env.insert("TZ".into(), self.cfg.timezone.clone());
        // Bildschirm (grafische Oberfläche, z. B. Installer mit Produktschlüssel): das Image startet
        // Xvfb + VNC auf DESKTOP_PORT, nur mit diesem Passwort; erreichbar nur über Node → Panel.
        if spec.template.features.iter().any(|f| f == DESKTOP_FEATURE) {
            env.insert("DISPLAY".into(), ":0".into());
            env.insert("NEXO_DESKTOP_PORT".into(), DESKTOP_PORT.to_string());
            env.insert(
                "NEXO_DESKTOP_PASSWORD".into(),
                self.desktop_password(spec.id),
            );
        }
        env
    }

    /// VNC-Passwort eines Servers (abgeleitet aus dem Node-Token, nirgends gespeichert).
    /// VNC nutzt nur 8 Zeichen – reicht als zweite Sperre; die erste ist, dass der Port
    /// ausschließlich vom Node aus erreichbar ist.
    pub fn desktop_password(&self, id: Uuid) -> String {
        use sha2::{Digest, Sha256};
        let h = Sha256::digest(format!("{}:desktop:{id}", self.cfg.token).as_bytes());
        h.iter().take(4).map(|b| format!("{b:02x}")).collect()
    }

    /// Adresse des Bildschirms im Container (nur im eigenen Netz des Containers).
    pub async fn desktop_addr(&self, server: &Server) -> Result<std::net::SocketAddr> {
        let spec = server.spec().await;
        if !spec.template.features.iter().any(|f| f == DESKTOP_FEATURE) {
            bail!("Dieses Spiel hat keinen Bildschirm");
        }
        if self.net.mode() != NetworkMode::Bridge {
            bail!("Bildschirm gibt es nur im Netzwerkmodus „bridge“");
        }
        if !matches!(server.state(), State::Running | State::Starting) {
            bail!("Server ist nicht gestartet");
        }
        let lease = self
            .net
            .lease(&server.container_id())
            .ok_or_else(|| anyhow!("Server ist nicht gestartet"))?;
        Ok(std::net::SocketAddr::new(
            std::net::IpAddr::V4(lease.ip),
            DESKTOP_PORT,
        ))
    }

    fn merge_env(image: &ImageInfo, ours: &BTreeMap<String, String>) -> Vec<String> {
        let mut map: BTreeMap<String, String> = image
            .config
            .env
            .iter()
            .filter_map(|e| {
                e.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string()))
            })
            .collect();
        map.extend(ours.iter().map(|(k, v)| (k.clone(), v.clone())));
        map.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
    }

    fn netns_path(lease: &Option<Lease>) -> Option<String> {
        lease.as_ref().map(|l| format!("/run/netns/{}", l.netns))
    }

    /// Fehlt eine Lizenz, die schon die Installation braucht (z. B. Download-Link oder
    /// Seriennummer des Kunden)? Dann als „wartet“ merken statt zu installieren – die Installation
    /// startet von selbst, sobald der Kunde sie einträgt (siehe `update`).
    async fn defer_install(&self, server: &Arc<Server>) -> bool {
        let mut spec = server.spec().await;
        let missing: Vec<String> = spec.template.missing_install_licenses(&spec.env).iter().map(|v| format!("„{}“", v.name)).collect();
        let waiting = !missing.is_empty() && spec.template.install.is_some();
        if waiting {
            server.daemon_msg(format!("Installation wartet: bitte zuerst {} eintragen – danach startet sie automatisch", missing.join(", ")));
        }
        if spec.install_waiting != waiting || (waiting && spec.installed) {
            spec.install_waiting = waiting;
            if waiting {
                spec.installed = false;
            }
            if let Err(e) = self.save(&spec).await {
                tracing::warn!("Server {} speichern: {e:#}", spec.id);
            }
            *server.spec.write().await = spec;
        }
        waiting
    }

    async fn run_install(&self, server: &Arc<Server>) -> Result<()> {
        let mut spec = server.spec().await;
        let Some(install) = spec.template.install.clone() else {
            spec.installed = true;
            self.save(&spec).await?;
            *server.spec.write().await = spec;
            return Ok(());
        };
        server.daemon_msg(format!("Lade Installations-Image {}", install.image));
        self.run_script(server, &spec, &install, false).await?;
        spec.installed = true;
        self.save(&spec).await?;
        *server.spec.write().await = spec;
        // Erster Start nach der Installation prüft immer (manche Installer laden eine andere
        // Fassung als das Startskript, z. B. Windows- statt Linux-Dateien).
        *server.update_checked_at.lock().unwrap() = None;
        Ok(())
    }

    /// Update vor dem Start: das Update-Skript des Gems im Serverordner (wie die Installation).
    /// Fehler verhindern den Start nicht – der Server läuft dann mit der bisherigen Version.
    async fn run_update(&self, server: &Arc<Server>) {
        let spec = server.spec().await;
        let Some(script) = spec.template.update_script(&spec.image) else {
            return;
        };
        server.daemon_msg("Suche nach Updates …");
        match self.run_script(server, &spec, &script, true).await {
            Ok(()) => server.daemon_msg("Update-Prüfung abgeschlossen"),
            Err(e) => server.daemon_msg(format!(
                "Update fehlgeschlagen – Server startet mit der bisherigen Version ({e:#})"
            )),
        }
    }

    /// Führt ein Installations- oder Update-Skript als root im abgeschotteten Installer-Container aus.
    async fn run_script(
        &self,
        server: &Arc<Server>,
        spec: &ServerSpec,
        install: &nexo_common::template::InstallScript,
        update: bool,
    ) -> Result<()> {
        let kind = if update { ScriptKind::Update } else { ScriptKind::Install };
        self.run_script_kind(server, spec, install, kind, BTreeMap::new()).await
    }

    /// Wie `run_script`, mit Art des Laufs (Zeitlimit, Log-Datei) und zusätzlichen Variablen.
    pub(crate) async fn run_script_kind(
        &self,
        server: &Arc<Server>,
        spec: &ServerSpec,
        install: &nexo_common::template::InstallScript,
        kind: ScriptKind,
        extra_env: BTreeMap<String, String>,
    ) -> Result<()> {
        let update = kind == ScriptKind::Update;
        let image = self.images.ensure(&install.image).await?;

        let install_dir = self.server_dir(spec.id).join("install");
        tokio::fs::create_dir_all(&install_dir).await?;
        tokio::fs::write(install_dir.join("install.sh"), &install.script).await?;

        let mut env = self.base_env(spec);
        // HOME nicht im Kundenordner: sonst würden dort abgelegte .gitconfig/.npmrc o. Ä. vom
        // Installer (root) ausgewertet.
        env.insert("HOME".into(), "/tmp".into());
        // Skripte, die für Installation und Update genutzt werden, können so unterscheiden.
        env.insert("NEXO_UPDATE".into(), if update { "1" } else { "0" }.into());
        env.extend(extra_env);
        // Spiel braucht ein echtes Steam-Konto, ein kostenloses reicht (z. B. Arma 3), und der
        // Kunde hat keins eingetragen: Download-Konto des Hosters vom Panel holen – nur für dieses
        // Skript, nie für den laufenden Gameserver.
        if kind != ScriptKind::Workshop && hoster_steam_wanted(spec) {
            if let Some(panel) = self.panel.get() {
                match panel.steam_account(spec.id).await {
                    Ok(Some((user, pass))) => {
                        env.insert("STEAM_USER".into(), user);
                        env.insert("STEAM_PASS".into(), pass);
                        env.insert("NEXO_STEAM_HOSTER".into(), "1".into());
                    }
                    Ok(None) => tracing::info!(server = %spec.id, "Kein Steam-Download-Konto im Panel hinterlegt"),
                    Err(e) => tracing::warn!(server = %spec.id, "Steam-Download-Konto nicht abrufbar: {e:#}"),
                }
            }
        }
        let (timeout, log_name) = match kind {
            ScriptKind::Update => (UPDATE_TIMEOUT, "update.log"),
            ScriptKind::Install => (INSTALL_TIMEOUT, "install.log"),
            ScriptKind::Workshop => (INSTALL_TIMEOUT, "workshop.log"),
        };
        let limits = Limits {
            memory_mb: spec.limits.memory_mb.max(1024),
            ..spec.limits.clone()
        };
        let cid = format!("{}-install", server.container_id());
        let lease = self.net.setup(&cid, "0.0.0.0", vec![]).await?;
        let result = async {
            let cspec = ContainerSpec {
                id: &cid,
                image: &image,
                args: vec![install.entrypoint.clone(), "/mnt/install/install.sh".into()],
                env: Self::merge_env(&image, &env),
                cwd: "/mnt/server".into(),
                // Workshop-Downloads laufen als Benutzer des Servers (kein root nötig; SteamCMD
                // scheitert als root an Dateien, die dem Server-Benutzer gehören).
                uid: if kind == ScriptKind::Workshop { spec.uid } else { 0 },
                gid: if kind == ScriptKind::Workshop { spec.uid } else { 0 },
                mounts: vec![
                    BindMount {
                        source: self.volume_dir(spec.id),
                        destination: "/mnt/server".into(),
                        readonly: false,
                    },
                    BindMount {
                        source: install_dir.clone(),
                        destination: "/mnt/install".into(),
                        readonly: true,
                    },
                ],
                limits: &limits,
                installer: true,
                netns: Self::netns_path(&lease),
                ip: lease.as_ref().map(|l| l.ip),
            };
            self.rt.prepare(&cspec)?;
            if kind == ScriptKind::Install {
                server.daemon_msg("Installationsskript läuft …");
            }
            let mut child = self.rt.spawn(&cid)?;
            drop(child.stdin.take());
            let log = Arc::new(Mutex::new((
                tokio::fs::File::create(self.server_dir(spec.id).join(log_name)).await?,
                0u64,
            )));
            let p1 = tokio::spawn(pump(
                server.clone(),
                child.stdout.take().unwrap(),
                Some(log.clone()),
            ));
            let p2 = tokio::spawn(pump(
                server.clone(),
                child.stderr.take().unwrap(),
                Some(log),
            ));
            // Installationen dürfen nicht ewig laufen (z. B. Mining im Installer).
            let status = match tokio::time::timeout(timeout, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    server.daemon_msg(if update {
                        "Update dauerte zu lange – abgebrochen"
                    } else {
                        "Installation dauerte zu lange – abgebrochen"
                    });
                    let _ = child.kill().await;
                    child.wait().await
                }
            };
            let _ =
                tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(p1, p2) }).await;
            anyhow::Ok(status?)
        }
        .await;
        self.rt.cleanup(&cid).await;
        self.net.teardown(&cid).await;

        let (vol, uid) = (self.volume_dir(spec.id), spec.uid);
        tokio::task::spawn_blocking(move || chown_tree(&vol, uid, uid)).await??;

        let status = result?;
        if !status.success() {
            bail!("Skript endete mit {status}");
        }
        Ok(())
    }

    pub async fn power(self: &Arc<Self>, server: Arc<Server>, action: PowerAction) -> Result<()> {
        match action {
            PowerAction::Start => {
                let _lock = server.power.lock().await;
                self.wake_cancel(&server).await;
                self.start(&server).await
            }
            PowerAction::Stop => {
                let _lock = server.power.lock().await;
                // Schlafender Server + „Stopp“: bleibt aus, ohne auf Spieler zu lauschen.
                self.wake_cancel(&server).await;
                self.stop(&server).await
            }
            PowerAction::Restart => {
                let _lock = server.power.lock().await;
                self.stop(&server).await?;
                self.start(&server).await
            }
            PowerAction::Update => {
                let _lock = server.power.lock().await;
                server.force_update.store(true, Ordering::SeqCst);
                self.stop(&server).await?;
                let res = self.start(&server).await;
                server.force_update.store(false, Ordering::SeqCst);
                res
            }
            PowerAction::Kill => {
                let st = server.state();
                if st == State::Offline
                    || (st == State::Installing && !server.updating.load(Ordering::SeqCst))
                {
                    return Ok(());
                }
                server.stop_requested.store(true, Ordering::SeqCst);
                if st == State::Installing || st == State::Starting {
                    // Noch kein Container (oder Update läuft): Start abbrechen statt Kill ins Leere.
                    server.kill_pending.store(true, Ordering::SeqCst);
                    if st == State::Installing {
                        let _ = self
                            .rt
                            .kill(&format!("{}-install", server.container_id()), "SIGKILL")
                            .await;
                    }
                    let _ = self.rt.kill(&server.container_id(), "SIGKILL").await;
                    return Ok(());
                }
                self.rt.kill(&server.container_id(), "SIGKILL").await
            }
        }
    }

    async fn start(self: &Arc<Self>, server: &Arc<Server>) -> Result<()> {
        if server.state() != State::Offline {
            bail!("Server ist nicht offline ({:?})", server.state());
        }
        let limit = server.spec.read().await.limits.disk_mb * MIB;
        if limit > 0 {
            let used = self.measure_disk(server).await;
            if used >= limit {
                let msg = format!("Speicherplatz voll ({} von {} MB) – Start nicht möglich. Bitte Dateien löschen.", used / MIB, limit / MIB);
                server.daemon_msg(msg.clone());
                bail!(msg);
            }
        }
        // Update vor dem Start: Gem mit Update-Skript, Schalter des Kunden an (Standard) oder
        // „Jetzt aktualisieren“. Images mit eigenem Update (SteamCMD) machen das im Startskript.
        server.kill_pending.store(false, Ordering::SeqCst);
        let (has_script, auto, installed) = server
            .with_spec(|s| {
                (
                    s.template.update.is_some(),
                    s.template.auto_update_effective(&s.env, s.auto_update),
                    s.installed,
                )
            })
            .await;
        if has_script && installed && (auto || server.force_update.load(Ordering::SeqCst)) {
            server.updating.store(true, Ordering::SeqCst);
            server.set_state(State::Installing);
            self.run_update(server).await;
            server.updating.store(false, Ordering::SeqCst);
            server.set_state(State::Offline);
            if server.kill_pending.swap(false, Ordering::SeqCst) {
                server.daemon_msg("Start abgebrochen");
                return Ok(());
            }
        }
        server.set_state(State::Starting);
        server.stop_requested.store(false, Ordering::SeqCst);
        server.health.lock().unwrap().starting_since = Some(chrono::Utc::now().timestamp());
        if let Err(e) = self.start_inner(server).await {
            server.mark_start_end(!server.stop_requested.load(Ordering::SeqCst));
            server.daemon_msg(format!("Start fehlgeschlagen: {e:#}"));
            self.cleanup_container(&server.container_id()).await;
            server.set_state(State::Offline);
            return Err(e);
        }
        Ok(())
    }

    async fn start_inner(self: &Arc<Self>, server: &Arc<Server>) -> Result<()> {
        let spec = server.spec().await;
        // Lizenz/Schlüssel des Kunden fehlt: ohne startet das Spiel nicht (bzw. wird gar nicht erst installiert).
        if let Some(v) = spec.template.missing_licenses(&spec.env).first() {
            bail!(
                "Bitte zuerst „{}“ eintragen – ohne startet der Server nicht",
                v.name
            );
        }
        if !spec.installed && spec.template.install.is_some() {
            bail!("Server ist noch nicht installiert");
        }
        server.daemon_msg(format!("Bereite Image {} vor", spec.image));
        let image = self.images.ensure(&spec.image).await?;

        let mut env = self.base_env(&spec);
        // Java nimmt ohne eigene Angabe nur ein Viertel des RAMs (bei 32 GB also 8 GB). So bekommt
        // jeder Java-Server den gebuchten RAM, passend aufgeteilt – eine Angabe in Startzeile/
        // user_jvm_args.txt (-Xmx) hat weiterhin Vorrang, eigene JAVA_TOOL_OPTIONS des Gems/Kunden ebenso.
        let fixed_xmx = {
            let (root, spec2) = (self.safe_root(&spec), spec.clone());
            tokio::task::spawn_blocking(move || explicit_xmx(&spec2, &root))
                .await
                .unwrap_or(false)
        };
        if fixed_xmx {
            server.daemon_msg("Arbeitsspeicher: feste Java-Angabe (-Xmx) gefunden – die gilt, automatische Aufteilung ist aus".to_string());
        } else if !env.contains_key("JAVA_TOOL_OPTIONS") && uses_java(&spec) {
            let root = self.safe_root(&spec);
            let mods_mb = tokio::task::spawn_blocking(move || mods_size_mb(&root))
                .await
                .unwrap_or(0);
            let learned = self.learned_reserve_mb(spec.id);
            if let Some(j) = crate::runtime::java_memory(spec.limits.memory_mb, mods_mb, learned) {
                env.insert("JAVA_TOOL_OPTIONS".into(), format!("-Xmx{}M", j.heap_mb));
                let why = if learned > 0 {
                    format!(", davon {learned} MB nach Speichermangel dazugelernt")
                } else {
                    String::new()
                };
                server.daemon_msg(format!(
                    "Arbeitsspeicher: {} MB für die Welt (Java-Heap), {} MB für Mods, Code und Threads{why}",
                    j.heap_mb, j.reserve_mb
                ));
            }
        }
        let bind_ip = self.bind_ip(&spec);
        // Datei-I/O (bis 8 MB je Datei, fsync) nicht auf den async-Workern ausführen.
        let errors = {
            let (root, files, ip, env2) = (
                self.safe_root(&spec),
                spec.template.config_files.clone(),
                bind_ip.clone(),
                env.clone(),
            );
            let (port, memory_mb) = (spec.allocation.port, spec.limits.memory_mb);
            tokio::task::spawn_blocking(move || {
                configfiles::apply_all(
                    &root,
                    &files,
                    &configfiles::Context {
                        ip: &ip,
                        port,
                        memory_mb,
                        env: &env2,
                    },
                )
            })
            .await?
        };
        for e in errors {
            server.daemon_msg(format!("Config-Datei übersprungen: {e}"));
        }

        let startup = render_placeholders(&spec.template.startup, |k| env.get(k).cloned());
        env.insert("STARTUP".into(), startup.clone());
        env.insert("HOME".into(), "/home/container".into());
        env.insert("USER".into(), "container".into());
        // „Jetzt aktualisieren“: einmalig AUTO_UPDATE erzwingen – das Startskript des Images
        // (z. B. SteamCMD in den Pterodactyl-Yolks) lädt dann vor dem Start die neueste Version.
        if server.force_update.swap(false, Ordering::SeqCst) {
            env.insert("AUTO_UPDATE".into(), "1".into());
            server.daemon_msg("Update wird beim Start ausgeführt …");
            server.update_check_running.store(true, Ordering::SeqCst);
        } else if env.get("AUTO_UPDATE").is_some_and(|v| v == "1") {
            // Schneller Neustart (z. B. nach Absturz oder Konfig-Änderung): wurde vor kurzem schon
            // geprüft, die Prüfung (SteamCMD: Anmelden + Abgleich, 10–30 s) überspringen.
            let recent = server
                .update_checked_at
                .lock()
                .unwrap()
                .filter(|t| t.elapsed() < UPDATE_CHECK_FRESH);
            if let Some(t) = recent {
                env.insert("AUTO_UPDATE".into(), "0".into());
                server.daemon_msg(format!(
                    "Update-Prüfung übersprungen – vor {} Min. geprüft (schneller Neustart)",
                    t.elapsed().as_secs() / 60
                ));
            } else {
                server.update_check_running.store(true, Ordering::SeqCst);
            }
        }

        let mut args: Vec<String> = image
            .config
            .entrypoint
            .iter()
            .chain(image.config.cmd.iter())
            .cloned()
            .collect();
        if args.is_empty() {
            args = vec!["/bin/sh".into(), "-c".into(), startup];
        }
        if self.cfg.demo {
            env.insert("NEXO_DEMO_LOG".into(), demo_log(&self.volume_dir(spec.id), &spec.template.done_markers));
            args = vec!["/bin/sh".into(), "-c".into(), DEMO_STUB.into()];
        }

        let cid = server.container_id();
        if let Some(p) = spec.allocation.ports().into_iter().find(|p| self.reserved_ports().contains(p)) {
            bail!("Port {p} gehört dem Node selbst (SSH, Node-Dienst, SFTP oder Datenbank) und darf nicht an einen Gameserver gehen – bitte im Panel einen anderen Port zuweisen");
        }
        let lease = self
            .net
            .setup(&cid, &spec.allocation.ip, spec.allocation.ports())
            .await?;
        let cspec = ContainerSpec {
            id: &cid,
            image: &image,
            args,
            env: Self::merge_env(&image, &env),
            cwd: "/home/container".into(),
            uid: spec.uid,
            gid: spec.uid,
            mounts: vec![BindMount {
                source: self.volume_dir(spec.id),
                destination: "/home/container".into(),
                readonly: false,
            }],
            limits: &spec.limits,
            installer: false,
            netns: Self::netns_path(&lease),
            ip: lease.as_ref().map(|l| l.ip),
        };
        let bundle = self.rt.prepare(&cspec)?;
        if let Some(lease) = &lease {
            tokio::fs::write(bundle.join("net.json"), serde_json::to_vec(lease)?).await?;
        }
        if server.kill_pending.load(Ordering::SeqCst) {
            bail!("abgebrochen (Kill)");
        }
        let mut conn = shim::spawn(&self.shim_dir, &cid, &bundle, &self.cfg.crun).await?;
        let netns = Self::netns_path(&lease);
        if spec.template.done_markers.is_empty() && netns.is_none() {
            server.set_state(State::Running);
        }
        // Zeilen, die der Gameserver schon ausgegeben hat, bevor wir verbunden waren (oft die ersten
        // Zeilen des Startskripts), nicht verlieren – auch für die „bereit“-Erkennung.
        for line in std::mem::take(&mut conn.history) {
            server.on_line(line, &spec.template.done_markers);
        }
        self.attach(server.clone(), conn, spec.template.done_markers.clone());
        if self.cfg.demo {
            let s = server.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(4)).await;
                s.promote_running();
            });
        } else if let Some(ns) = netns {
            Self::watch_port(server.clone(), ns, spec.allocation.port, !spec.template.done_markers.is_empty());
        }
        // Kill kam genau während des Startens: jetzt gibt es den Container – beenden.
        if server.kill_pending.swap(false, Ordering::SeqCst) {
            let _ = self.rt.kill(&cid, "SIGKILL").await;
        }
        Ok(())
    }

    /// „Läuft“-Erkennung über den Spielport (siehe `ready.rs`), solange der Server startet:
    /// - ohne Erkennungstext: „läuft“, sobald der Hauptport offen ist;
    /// - mit Erkennungstext: der Text hat Vorrang; ist der Port aber schon 90 s offen und der
    ///   Text kam nicht (z. B. nach einem Spiel-Update), gilt der Server trotzdem als gestartet.
    /// Öffnet ein Server ohne Erkennungstext nach 10 Minuten keinen Port, wird er wie früher
    /// als gestartet angezeigt (lieber „läuft“ als ewig „startet“).
    fn watch_port(server: Arc<Server>, netns: String, port: u16, has_markers: bool) {
        const MARKER_GRACE: Duration = Duration::from_secs(90);
        const NO_PORT_FALLBACK: Duration = Duration::from_secs(600);
        tokio::spawn(async move {
            let begin = Instant::now();
            let mut open_since: Option<Instant> = None;
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if server.state() != State::Starting {
                    return;
                }
                let ns = netns.clone();
                let open = tokio::task::spawn_blocking(move || crate::ready::ports_in_netns(&ns))
                    .await
                    .ok()
                    .and_then(|r| r.map_err(|e| tracing::debug!("Port-Prüfung: {e:#}")).ok())
                    .is_some_and(|p| p.contains(&port));
                if open {
                    let since = *open_since.get_or_insert_with(Instant::now);
                    if !has_markers {
                        server.promote_running();
                        return;
                    }
                    if since.elapsed() >= MARKER_GRACE {
                        if server.promote_running() {
                            server.daemon_msg(format!("Port {port} ist seit 90 Sekunden offen – Server gilt als gestartet (der erwartete Text kam nicht in der Konsole)"));
                        }
                        return;
                    }
                } else {
                    open_since = None;
                }
                if !has_markers && begin.elapsed() >= NO_PORT_FALLBACK {
                    if server.promote_running() {
                        server.daemon_msg(format!("Port {port} ist nach 10 Minuten noch nicht offen – lauscht der Server auf einem anderen Port?"));
                    }
                    return;
                }
            }
        });
    }

    /// Verbindet einen Server mit seinem Shim und verarbeitet Ausgaben bis zum Ende.
    fn attach(self: &Arc<Self>, server: Arc<Server>, conn: ShimConn, markers: Vec<String>) {
        let ShimConn {
            started_at,
            history: _,
            mut reader,
            writer,
        } = conn;
        let elapsed = (chrono::Utc::now().timestamp() - started_at).max(0) as u64;
        *server.started_at.lock().unwrap() =
            Instant::now().checked_sub(Duration::from_secs(elapsed));
        *server.cpu_sample.lock().unwrap() = None;
        let mgr = self.clone();
        tokio::spawn(async move {
            *server.shim.lock().await = Some(writer);
            let mut exit = None;
            while let Ok(Some(line)) = reader.next_line().await {
                match serde_json::from_str::<ShimMsg>(&line) {
                    Ok(ShimMsg::Line { d }) => server.on_line(d, &markers),
                    Ok(ShimMsg::Exit { code, signal }) => {
                        exit = Some(shim::ExitInfo { code, signal });
                        break;
                    }
                    _ => {}
                }
            }
            *server.shim.lock().await = None;
            let cid = server.container_id();
            let exit = exit.or_else(|| shim::read_exit(&mgr.shim_dir, &cid));
            if exit.is_none() {
                server.daemon_msg("Verbindung zum Shim verloren – Container wird beendet");
                let _ = mgr.rt.kill(&cid, "SIGKILL").await;
            }
            let oom = exit.is_some()
                && tokio::task::spawn_blocking({
                    let c = cid.clone();
                    move || crate::runtime::oom_killed_recently(&c)
                })
                .await
                .unwrap_or(false);
            mgr.cleanup_container(&cid).await;
            if oom && !server.stop_requested.load(Ordering::SeqCst) {
                mgr.on_out_of_memory(&server).await;
            }
            mgr.finish(&server, exit, false);
        });
    }

    fn finish(&self, server: &Server, exit: Option<shim::ExitInfo>, while_offline: bool) {
        *server.started_at.lock().unwrap() = None;
        *server.stats.lock().unwrap() = Stats::default();
        let requested = server.stop_requested.swap(false, Ordering::SeqCst);
        server.mark_start_end(!requested && !while_offline);
        let status = shim::describe_exit(&exit);
        let clean = exit.as_ref().is_some_and(|e| e.code == Some(0));
        let kind = match (requested, clean) {
            (true, _) => "stopped",
            (false, true) => "selfstop",
            (false, false) => "crash",
        };
        *server.last_exit.lock().unwrap() = Some((chrono::Utc::now().timestamp(), kind));
        match (while_offline, requested, clean) {
            (true, _, _) => server.daemon_msg(format!(
                "Server wurde beendet, während der Daemon offline war ({status})"
            )),
            (false, true, _) => server.daemon_msg(format!("Server gestoppt ({status})")),
            // Ohne Stopp-Befehl, aber sauber beendet: z. B. Minecraft ohne akzeptierte EULA.
            (false, false, true) => {
                server.daemon_msg(format!("Server hat sich von selbst beendet ({status})"))
            }
            (false, false, false) => {
                server.daemon_msg(format!("Server unerwartet beendet ({status})"))
            }
        }
        server.set_state(State::Offline);
    }

    fn learned_path(&self, id: Uuid) -> PathBuf {
        self.server_dir(id).join("memory_learned_mb")
    }

    /// Zusätzlich zurückgehaltener RAM aus früheren Speichermangel-Abstürzen.
    fn learned_reserve_mb(&self, id: Uuid) -> u64 {
        std::fs::read_to_string(self.learned_path(id))
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Der Kernel hat den Server beendet, weil der Container-RAM voll war. Meist braucht Java
    /// außerhalb des Heaps mehr als gedacht (viele Mods/Threads): beim nächsten Start mehr Reserve.
    async fn on_out_of_memory(&self, server: &Server) {
        let spec = server.spec().await;
        tracing::warn!(server = %spec.id, "Speichermangel (OOM-Kill)");
        if !uses_java(&spec) {
            server.daemon_msg(
                "Server wurde beendet: Arbeitsspeicher voll. Bitte mehr RAM buchen.".to_string(),
            );
            return;
        }
        let ours = !spec.env.contains_key("JAVA_TOOL_OPTIONS") && {
            let (root, spec2) = (self.safe_root(&spec), spec.clone());
            !tokio::task::spawn_blocking(move || explicit_xmx(&spec2, &root))
                .await
                .unwrap_or(true)
        };
        let memory = spec.limits.memory_mb;
        let learned = self.learned_reserve_mb(spec.id);
        let next = learned + crate::runtime::learn_step_mb(memory);
        // Nur solange der Heap dadurch nicht unter die Hälfte fällt (darüber hilft nur mehr RAM).
        let root = self.safe_root(&spec);
        let mods_mb = tokio::task::spawn_blocking(move || mods_size_mb(&root))
            .await
            .unwrap_or(0);
        let room = crate::runtime::java_memory(memory, mods_mb, next)
            .is_some_and(|j| j.reserve_mb < memory / 2);
        if ours && room {
            let _ = tokio::fs::write(self.learned_path(spec.id), next.to_string()).await;
            server.daemon_msg(format!(
                "Server wurde beendet: Arbeitsspeicher voll. Beim nächsten Start bekommen Mods, Code und Threads {} MB mehr Platz (die Welt entsprechend weniger).",
                next - learned
            ));
        } else {
            server.daemon_msg(
                "Server wurde beendet: Arbeitsspeicher voll. Bitte mehr RAM buchen – oder eine feste -Xmx-Angabe (Startzeile, user_jvm_args.txt) verkleinern.".to_string(),
            );
        }
    }

    async fn cleanup_container(&self, cid: &str) {
        // Reihenfolge: Container entfernen (crun delete --force beendet ihn), dann den Shim.
        self.rt.cleanup(cid).await;
        shim::stop_unit(cid).await;
        self.net.teardown(cid).await;
        let _ = tokio::fs::remove_file(shim::exit_path(&self.shim_dir, cid)).await;
        let _ = tokio::fs::remove_file(shim::socket_path(&self.shim_dir, cid)).await;
    }

    /// Nach einem Daemon-Neustart: laufende Server wieder übernehmen, Reste aufräumen.
    async fn recover(self: &Arc<Self>) {
        let Ok(entries) = std::fs::read_dir(RUN_ROOT) else {
            return;
        };
        let servers: HashMap<String, Arc<Server>> = self
            .list()
            .await
            .into_iter()
            .map(|s| (s.container_id(), s))
            .collect();
        for entry in entries.flatten() {
            let Some(cid) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let server = servers.get(&cid).cloned();
            let (Some(server), false) = (server, cid.ends_with("-install")) else {
                tracing::warn!(container = %cid, "räume verwaisten Container auf");
                let _ = self.rt.kill(&cid, "SIGKILL").await;
                self.cleanup_container(&cid).await;
                continue;
            };
            match shim::connect(&self.shim_dir, &cid).await {
                Ok(conn) => {
                    let mut netns = None;
                    if let Ok(raw) = std::fs::read(entry.path().join("net.json")) {
                        match serde_json::from_slice::<Lease>(&raw) {
                            Ok(lease) => {
                                netns = Self::netns_path(&Some(lease.clone()));
                                self.net.restore(&cid, lease)
                            }
                            Err(e) => tracing::error!(container = %cid, "net.json: {e}"),
                        }
                    }
                    let markers = server.spec.read().await.template.done_markers.clone();
                    let ready = markers.is_empty()
                        || conn
                            .history
                            .iter()
                            .any(|l| markers.iter().any(|m| l.contains(m.as_str())));
                    {
                        let mut h = server.history.lock().unwrap();
                        h.clear();
                        for l in &conn.history {
                            h.push(l.clone());
                        }
                    }
                    server.set_state(if ready {
                        State::Running
                    } else {
                        State::Starting
                    });
                    server.daemon_msg("Daemon neu gestartet – laufender Server übernommen");
                    if let (false, Some(ns)) = (ready, netns) {
                        let port = server.spec.read().await.allocation.port;
                        Self::watch_port(server.clone(), ns, port, true);
                    }
                    self.attach(server, conn, markers);
                }
                Err(_) => {
                    let exit = shim::read_exit(&self.shim_dir, &cid);
                    let _ = self.rt.kill(&cid, "SIGKILL").await;
                    self.cleanup_container(&cid).await;
                    self.finish(&server, exit, true);
                }
            }
        }
        // Portweiterleitungen aller übernommenen Server mit EINEM nft-Lauf herstellen.
        if let Err(e) = self.net.apply_rules().await {
            tracing::error!("Netzwerk wiederherstellen: {e:#}");
        }
    }

    async fn stop(&self, server: &Arc<Server>) -> Result<()> {
        match server.state() {
            State::Offline => return Ok(()),
            State::Installing => bail!("Installation läuft"),
            _ => {}
        }
        server.set_state(State::Stopping);
        server.stop_requested.store(true, Ordering::SeqCst);
        let cid = server.container_id();
        let stop = server.spec.read().await.template.stop.clone();
        let sent = match stop {
            StopAction::Command(cmd) => self.write_stdin(server, &cmd).await,
            StopAction::Signal(sig) => self.rt.kill(&cid, &sig).await,
        };
        if let Err(e) = sent {
            server.daemon_msg(format!("Stop-Befehl fehlgeschlagen ({e:#}), sende SIGTERM"));
            let _ = self.rt.kill(&cid, "SIGTERM").await;
        }
        if !server
            .wait_offline(Duration::from_secs(self.cfg.stop_timeout_secs))
            .await
        {
            server.daemon_msg("Server reagiert nicht, wird beendet (SIGKILL)");
            let _ = self.rt.kill(&cid, "SIGKILL").await;
            if !server.wait_offline(Duration::from_secs(15)).await {
                bail!("Server konnte nicht gestoppt werden");
            }
        }
        Ok(())
    }

    async fn write_stdin(&self, server: &Server, line: &str) -> Result<()> {
        let mut guard = server.shim.lock().await;
        let shim = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Server läuft nicht"))?;
        let msg = ClientMsg::Stdin {
            d: format!("{}\n", line.trim_end_matches(['\r', '\n'])),
        };
        let mut raw = serde_json::to_string(&msg)?;
        raw.push('\n');
        shim.write_all(raw.as_bytes())
            .await
            .context("an Shim senden")?;
        Ok(())
    }

    pub async fn command(&self, server: &Server, line: &str) -> Result<()> {
        if !matches!(server.state(), State::Running | State::Starting) {
            bail!("Server läuft nicht");
        }
        if line.len() > 4096 || line.contains('\0') {
            bail!("ungültiger Befehl");
        }
        // Der Stopp-Befehl des Gems in der Konsole („stop“) ist ein gewollter Stopp, kein Absturz.
        if let StopAction::Command(cmd) = &server.spec.read().await.template.stop {
            if line
                .trim()
                .trim_start_matches('/')
                .eq_ignore_ascii_case(cmd.trim().trim_start_matches('/'))
            {
                server.stop_requested.store(true, Ordering::SeqCst);
            }
        }
        self.write_stdin(server, line).await
    }
}

/// Liest Ausgaben des Installations-Containers zeilenweise in Konsole und Logdatei.
async fn pump(
    server: Arc<Server>,
    reader: impl AsyncRead + Unpin,
    log: Option<Arc<Mutex<(tokio::fs::File, u64)>>>,
) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        match (&mut reader)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut buf)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if let Some(log) = &log {
            let mut l = log.lock().await;
            if l.1 < INSTALL_LOG_MAX {
                l.1 += buf.len() as u64;
                let _ = l.0.write_all(&buf).await;
            }
        }
        server.push_line(
            String::from_utf8_lossy(&buf)
                .trim_end_matches(['\n', '\r'])
                .to_string(),
        );
    }
}

/// Setzt den Besitzer aller Dateien – ausschließlich über Datei-Deskriptoren.
/// Ein Kunde kann während des Laufs Ordner gegen Symlinks tauschen; `O_NOFOLLOW` und
/// `fchownat(AT_SYMLINK_NOFOLLOW)` sorgen dafür, dass dabei nie etwas außerhalb verändert wird.
fn chown_tree(root: &Path, uid: u32, gid: u32) -> Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    fn open_dir(parent: i32, name: &std::ffi::CStr) -> Option<OwnedFd> {
        let fd = unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY | libc::O_CLOEXEC,
            )
        };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }
    fn walk(dir: &OwnedFd, uid: u32, gid: u32, depth: u32) -> Result<()> {
        if depth > 256 {
            return Ok(());
        }
        let mut subdirs = Vec::new();
        for e in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let e = e?;
            let name = std::ffi::CString::new(e.file_name().as_bytes())?;
            unsafe {
                libc::fchownat(
                    dir.as_raw_fd(),
                    name.as_ptr(),
                    uid,
                    gid,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                subdirs.push(name);
            }
        }
        for name in subdirs {
            // Ist der Ordner inzwischen ein Symlink, schlägt O_NOFOLLOW fehl → überspringen.
            if let Some(fd) = open_dir(dir.as_raw_fd(), &name) {
                walk(&fd, uid, gid, depth + 1)?;
            }
        }
        Ok(())
    }
    let c = std::ffi::CString::new(root.as_os_str().as_bytes())?;
    let Some(fd) = open_dir(libc::AT_FDCWD, &c) else {
        return Ok(());
    };
    if unsafe { libc::fchown(fd.as_raw_fd(), uid, gid) } != 0 {
        bail!("Besitzer setzen: {}", std::io::Error::last_os_error());
    }
    walk(&fd, uid, gid, 0)
}

/// Wie oft (in Minuten) ein laufender Server gemessen wird – je voller, desto öfter. Zählen heißt
/// ohne Kernel-Quotas: jede Datei anfassen. Bei großen Servern (Rust, ARK …) mit Zehntausenden
/// Dateien spart das den Großteil der Plattenzugriffe; nahe am Limit bleibt es bei jeder Minute.
/// Schreiben über Dateimanager/SFTP prüft ohnehin sofort (`check_space`).
pub(crate) fn disk_interval(used: u64, limit: u64, kernel: bool) -> u64 {
    if kernel {
        return 1; // Kernel-Quota: eine einzige Abfrage, kostet nichts
    }
    if limit == 0 {
        return 10;
    }
    match used.saturating_mul(100) / limit {
        0..50 => 10,
        50..80 => 3,
        _ => 1,
    }
}

/// Misst regelmäßig die Plattenbelegung (laufende Server je nach Füllstand 1–10 Minuten, andere
/// alle 10 Minuten) und stoppt Server, die ihr Limit überschreiten (ohne Kernel-Quotas kann nur so
/// durchgesetzt werden).
/// Images, die kein Server dieses Nodes braucht und die das Panel nicht vorrätig haben will,
/// nach einem Tag löschen (sonst füllt sich die Platte mit Images gelöschter/umgezogener Server).
/// Siehe `Manager::sweep_strays`.
fn sweep_dirs(root: &std::path::Path, known: &std::collections::HashSet<Uuid>, min_age: Duration) -> u64 {
    let mut removed = 0u64;
    let old = |p: &std::path::Path| {
        std::fs::symlink_metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= min_age)
    };
    for sub in ["volumes", "servers"] {
        let Ok(entries) = std::fs::read_dir(root.join(sub)) else { continue };
        for e in entries.flatten() {
            let Some(id) = e.file_name().to_str().and_then(|n| Uuid::parse_str(n).ok()) else { continue };
            let path = e.path();
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if !is_dir || known.contains(&id) || root.join("servers").join(id.to_string()).join("spec.json").exists() || !old(&path) {
                continue;
            }
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    tracing::info!("Rest ohne Server entfernt: {}", path.display());
                    removed += 1;
                }
                Err(e) => tracing::warn!("{} entfernen: {e}", path.display()),
            }
        }
    }
    removed
}

#[cfg(test)]
mod sweep_tests {
    use super::*;

    #[test]
    fn removes_only_old_unknown_dirs_without_spec() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let (known, stray, broken, fresh) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        for id in [known, stray, broken, fresh] {
            std::fs::create_dir_all(r.join("volumes").join(id.to_string()).join("world")).unwrap();
        }
        std::fs::create_dir_all(r.join("servers").join(known.to_string())).unwrap();
        std::fs::write(r.join("servers").join(known.to_string()).join("spec.json"), "{}").unwrap();
        std::fs::create_dir_all(r.join("servers").join(stray.to_string()).join("backups")).unwrap();
        // Server mit unlesbarer Beschreibung: nie anfassen.
        std::fs::create_dir_all(r.join("servers").join(broken.to_string())).unwrap();
        std::fs::write(r.join("servers").join(broken.to_string()).join("spec.json"), "kaputt").unwrap();
        // Symlink nach außen im Volume: darf beim Löschen nicht verfolgt werden.
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("wichtig"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), r.join("volumes").join(stray.to_string()).join("link")).unwrap();
        // „fresh“ ist zu jung: mit Mindestalter 1 h bleibt alles stehen.
        assert_eq!(sweep_dirs(r, &[known].into(), Duration::from_secs(3600)), 0);
        // Mindestalter 0: nur „stray“ (Volume + Server-Ordner) und „fresh“ (nur Volume) gehen weg.
        let n = sweep_dirs(r, &[known].into(), Duration::ZERO);
        assert_eq!(n, 3);
        assert!(r.join("volumes").join(known.to_string()).exists());
        assert!(r.join("volumes").join(broken.to_string()).exists());
        assert!(!r.join("volumes").join(stray.to_string()).exists());
        assert!(!r.join("servers").join(stray.to_string()).exists());
        assert!(outside.path().join("wichtig").exists());
    }
}

async fn image_gc_loop(mgr: Arc<Manager>) {
    tokio::time::sleep(Duration::from_secs(15 * 60)).await;
    loop {
        mgr.sweep_strays().await;
        match mgr.image_gc(Duration::from_secs(24 * 3600)).await {
            Ok((0, 0)) => {}
            Ok((n, bytes)) => tracing::info!(
                images = n,
                freed_mb = bytes >> 20,
                "Unbenutzte Images gelöscht"
            ),
            Err(e) => tracing::warn!("Images aufräumen: {e:#}"),
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

async fn disk_loop(mgr: Arc<Manager>) {
    let mut round: u64 = 0;
    loop {
        for server in mgr.list().await {
            let active = matches!(server.state(), State::Starting | State::Running);
            let every = if active {
                let limit = server.spec.read().await.limits.disk_mb * MIB;
                disk_interval(
                    server.disk_used.load(Ordering::Relaxed),
                    limit,
                    mgr.quota_kernel,
                )
            } else if server.disk_touched.load(Ordering::Relaxed) {
                // Gestoppt, aber Dateien geändert: bald neu messen.
                10
            } else {
                // Gestoppt und unverändert: nur stündlich (z. B. nach Löschen per SFTP).
                60
            };
            // Gerade gestartet (noch nie gemessen): sofort messen.
            let never = server.disk_measured.lock().unwrap().is_none();
            if !never && !round.is_multiple_of(every) {
                continue;
            }
            let used = mgr.measure_disk(&server).await;
            let limit = server.spec.read().await.limits.disk_mb * MIB;
            if limit > 0 && used > limit && active && !mgr.quota_kernel {
                server.daemon_msg(format!(
                    "Speicherplatz überschritten ({} von {} MB) – Server wird gestoppt",
                    used / MIB,
                    limit / MIB
                ));
                let (mgr, server) = (mgr.clone(), server.clone());
                tokio::spawn(async move {
                    if let Err(e) = mgr.power(server, PowerAction::Stop).await {
                        tracing::warn!("Stopp wegen Speicherplatz: {e:#}");
                    }
                });
            }
        }
        round += 1;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn stats_loop(mgr: Arc<Manager>) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut round: u64 = 0;
    loop {
        tick.tick().await;
        round += 1;
        // Server, deren Konsole gerade niemand offen hat, nur alle 6 s – spart bei vielen Servern
        // den Großteil der cgroup-Lesezugriffe.
        let due: Vec<Arc<Server>> = mgr
            .list()
            .await
            .into_iter()
            .filter(|s| {
                matches!(
                    s.state(),
                    State::Starting | State::Running | State::Stopping
                )
            })
            .filter(|s| s.events.receiver_count() > 0 || round.is_multiple_of(3))
            .collect();
        if due.is_empty() {
            continue;
        }
        // Alle cgroup-Dateien in EINEM Blocking-Task lesen, nicht auf den async-Workern.
        let ids: Vec<String> = due.iter().map(|s| s.container_id()).collect();
        let Ok(readings) = tokio::task::spawn_blocking(move || {
            ids.iter()
                .map(|id| (read_cgroup_stats(id), crate::net::traffic(id)))
                .collect::<Vec<_>>()
        })
        .await
        else {
            continue;
        };
        for (server, (cg, traffic)) in due.into_iter().zip(readings) {
            let Some(cg) = cg else { continue };
            let (net_rx_bytes, net_tx_bytes) = traffic.unwrap_or_default();
            let now = Instant::now();
            let cpu_percent = {
                let mut sample = server.cpu_sample.lock().unwrap();
                let pct = match *sample {
                    Some((t, usec)) if cg.cpu_usage_usec >= usec => {
                        let elapsed = now.duration_since(t).as_micros().max(1) as f64;
                        (cg.cpu_usage_usec - usec) as f64 / elapsed * 100.0
                    }
                    _ => 0.0,
                };
                *sample = Some((now, cg.cpu_usage_usec));
                (pct * 10.0).round() / 10.0
            };
            let (limit_mb, disk_mb) = {
                let spec = server.spec.read().await;
                (spec.limits.memory_mb, spec.limits.disk_mb)
            };
            let uptime = server
                .started_at
                .lock()
                .unwrap()
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(0);
            let stats = Stats {
                memory_bytes: cg.memory_bytes,
                memory_limit_bytes: limit_mb * 1024 * 1024,
                cpu_percent,
                pids: cg.pids,
                uptime_secs: uptime,
                disk_bytes: server.disk_used(),
                disk_limit_bytes: disk_mb * MIB,
                net_rx_bytes,
                net_tx_bytes,
            };
            *server.stats.lock().unwrap() = stats.clone();
            let _ = server.events.send(Event::Stats(stats));
        }
    }
}

/// Größe der installierten Mods/Plugins (`.jar` in mods/ und plugins/) in MB – ihr Code liegt
/// in Java außerhalb des Heaps. Fehler (Ordner fehlt) zählen als 0.
fn mods_size_mb(root: &SafeRoot) -> u64 {
    let mut bytes = 0u64;
    for dir in ["mods", "plugins"] {
        for (name, meta) in root.list_meta(dir).unwrap_or_default() {
            if meta.is_file() && name.to_ascii_lowercase().ends_with(".jar") {
                bytes += meta.len();
            }
        }
    }
    bytes >> 20
}

/// Läuft hier Java? Nur dann teilt der Node den RAM in Heap und Reserve auf – Wine-/Steam-Spiele
/// u. Ä. bekommen den Container-RAM ohnehin komplett.
fn uses_java(spec: &ServerSpec) -> bool {
    let s = spec.template.startup.to_ascii_lowercase();
    spec.image.to_ascii_lowercase().contains("java")
        || ["java", "-jar", "jre", "jvm"].iter().any(|k| s.contains(k))
}

/// Setzt der Server selbst eine feste Heap-Grenze? In Startzeile/Variablen oder – wenn über
/// run.sh bzw. @user_jvm_args.txt gestartet wird – in user_jvm_args.txt (aktive Zeilen).
fn explicit_xmx(spec: &ServerSpec, root: &SafeRoot) -> bool {
    let has = |t: &str| {
        t.split_whitespace()
            .any(|w| w.starts_with("-Xmx") || w.starts_with("-XX:MaxHeapSize"))
    };
    if has(&spec.template.startup) || spec.env.values().any(|v| has(v)) {
        return true;
    }
    let uses_args_file =
        spec.template.startup.contains("user_jvm_args") || spec.template.startup.contains("run.sh");
    uses_args_file
        && root.read("user_jvm_args.txt", 64 * 1024).is_ok_and(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#'))
                .any(has)
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn disk_measured_more_often_when_full() {
        let gb = 1024 * 1024 * 1024;
        assert_eq!(super::disk_interval(gb, 10 * gb, false), 10);
        assert_eq!(super::disk_interval(6 * gb, 10 * gb, false), 3);
        assert_eq!(super::disk_interval(9 * gb, 10 * gb, false), 1);
        assert_eq!(
            super::disk_interval(20 * gb, 10 * gb, false),
            1,
            "überschritten"
        );
        assert_eq!(super::disk_interval(gb, 0, false), 10, "unbegrenzt");
        assert_eq!(super::disk_interval(gb, 10 * gb, true), 1, "Kernel-Quota");
    }
}

/// Vom Image ausgegebene Startzeile (`:/home/container$ …` bzw. `container~ …`): enthält oft den Text
/// der Startmeldung selbst und darf den Server deshalb nicht als „läuft“ markieren.
/// Attrappe für Vorführ-Nodes: gibt die gespeicherte Konsole aus und wartet auf „stop“ oder ein Signal.
/// Kein Spiel, kein offener Port.
const DEMO_STUB: &str = r#"trap 'exit 0' INT TERM HUP
printf '%s\n' "$NEXO_DEMO_LOG"
while :; do
  if read -r l; then
    case "$l" in stop|end|quit|exit|shutdown) exit 0 ;; esac
  else
    sleep 3600 & wait $!
  fi
done"#;

/// Letzte Zeilen der echten Spielkonsole (Minecraft: logs/latest.log) für die Attrappe –
/// IP-Adressen werden unkenntlich gemacht (Spieler-Logins, Bind-Adressen).
fn demo_log(volume: &std::path::Path, markers: &[String]) -> String {
    let text = std::fs::read(volume.join("logs/latest.log"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut lines: Vec<&str> = text.lines().collect();
    // Nur bis zur „bereit“-Meldung – das Herunterfahren vom letzten echten Lauf nicht zeigen.
    if let Some(i) = lines.iter().position(|l| markers.iter().any(|m| !m.is_empty() && l.contains(m.as_str()))) {
        lines.truncate(i + 1);
    }
    let tail = &lines[lines.len().saturating_sub(60)..];
    let out = if tail.is_empty() {
        "[Demo] Server started\n[Demo] Ready".to_string()
    } else {
        tail.iter().map(|l| mask_ips(l)).collect::<Vec<_>>().join("\n")
    };
    out.chars().take(32 * 1024).collect()
}

/// IPv4-Adressen in einer Zeile durch `x.x.x.x` ersetzen.
fn mask_ips(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let mut parts = 0;
        let mut j = i;
        while parts < 4 {
            let d0 = j;
            while j < b.len() && b[j].is_ascii_digit() && j - d0 < 3 {
                j += 1;
            }
            if j == d0 {
                break;
            }
            parts += 1;
            if parts < 4 {
                if j < b.len() && b[j] == b'.' {
                    j += 1;
                } else {
                    break;
                }
            }
        }
        let boundary_before = start == 0 || !(b[start - 1].is_ascii_digit() || b[start - 1] == b'.');
        if parts == 4 && boundary_before && (j >= b.len() || !b[j].is_ascii_digit()) {
            out.push_str("x.x.x.x");
            i = j;
        } else {
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod demo_tests {
    #[test]
    fn ips_werden_verdeckt() {
        assert_eq!(super::mask_ips("Steve[/94.103.172.121:51234] logged in"), "Steve[/x.x.x.x:51234] logged in");
        assert_eq!(super::mask_ips("Version 1.21.4 ok"), "Version 1.21.4 ok");
        assert_eq!(super::mask_ips("äö 10.0.0.1"), "äö x.x.x.x");
    }
}

fn is_startup_echo(line: &str) -> bool {
    let mut rest = line;
    while let Some(r) = rest.strip_prefix('\u{1b}') {
        rest = r.trim_start_matches(|c: char| c == '[' || c == ';' || c.is_ascii_digit());
        rest = rest.get(1..).unwrap_or("");
    }
    rest.starts_with(":/home/container$") || rest.starts_with("container~ ")
}

#[cfg(test)]
mod startup_echo_tests {
    use super::is_startup_echo;
    #[test]
    fn erkennt_startzeile() {
        assert!(is_startup_echo(":/home/container$ ./srv; echo Server ist bereit"));
        assert!(is_startup_echo("\u{1b}[1m\u{1b}[33mcontainer~ \u{1b}[0mjava -jar server.jar"));
        assert!(!is_startup_echo("Server ist bereit"));
        assert!(!is_startup_echo("[12:00:00] Done (3.2s)! For help, type \"help\""));
    }
}
