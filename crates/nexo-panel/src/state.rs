//! Gemeinsamer Zustand des Panels.

use crate::{crypto::SecretBox, node_client::NodeClient};
use anyhow::Result;
use nexo_common::{env_or, env_required};
use sqlx::PgPool;
use std::{collections::HashMap, sync::Arc, time::Instant};
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub secrets: SecretBox,
    pub cfg: Arc<PanelConfig>,
    pub login_limiter: Arc<std::sync::Mutex<HashMap<String, (u32, Instant)>>>,
    /// Standard-Mandant (Self-hosted: genau einer).
    pub tenant_id: Uuid,
    /// Wiederverwendete Node-Clients (Verbindungs-Pool). Der Schlüssel enthält alle
    /// Verbindungsdaten, damit geänderte Nodes nie einen veralteten Client bekommen.
    pub node_clients: Arc<std::sync::Mutex<HashMap<String, NodeClient>>>,
    pub site: Arc<crate::site::Site>,
    /// Aktuelles Erscheinungsbild (bei jedem Seitenaufruf gebraucht, daher im Speicher).
    pub branding: Arc<std::sync::RwLock<crate::branding::Cached>>,
    /// index.html der Weboberfläche als Vorlage für das Einsetzen des Designs.
    pub index_html: Option<Arc<String>>,
    /// Gültige Einrichtungs-Sitzungen (SHA-256 des Cookies → Ablauf).
    pub setup_sessions: Arc<std::sync::Mutex<HashMap<String, Instant>>>,
    /// Anfragen pro API-Schlüssel und Minute.
    pub api_rate: Arc<std::sync::Mutex<HashMap<Uuid, (u32, Instant)>>>,
    /// Einmal-Tickets für eingebettete Konsolen (SHA-256 → Server, Ablauf).
    pub console_tickets: Arc<std::sync::Mutex<HashMap<String, (Uuid, Instant)>>>,
    /// Zuletzt gesehener Zustand je Server (für Webhooks „installiert“/„Status geändert“).
    pub server_states: Arc<std::sync::Mutex<HashMap<Uuid, (String, bool)>>>,
    /// Für Bausteine freigegebene Webseiten (CORS).
    pub embed_origins: Arc<std::sync::RwLock<Vec<String>>>,
    /// Kurzzeit-Cache des Server-Zustands je Node (Listen + Webhook-Wächter teilen sich die Abfrage).
    pub node_status: Arc<std::sync::Mutex<HashMap<Uuid, NodeStatusEntry>>>,
    /// Kunden-Login erlaubt (abschaltbar unter API & Webseite) – im Speicher.
    pub customer_login: Arc<std::sync::atomic::AtomicBool>,
    /// Node-Verbindungen je ID (spart die Datenbankabfrage bei jedem Node-Aufruf).
    pub node_by_id: Arc<std::sync::Mutex<HashMap<Uuid, (Instant, NodeClient)>>>,
}

/// Zeitpunkt der Abfrage + Zustand aller Server eines Nodes.
pub type NodeStatusEntry = (Instant, Option<Arc<Vec<serde_json::Value>>>);

pub struct PanelConfig {
    /// Cookies nur über HTTPS senden (in Produktion hinter TLS immer an).
    pub secure_cookies: bool,
    pub session_days: i64,
    /// Feste Adresse, unter der Nodes das Panel erreichen (sonst https://<Domain>).
    pub public_url_override: Option<String>,
    /// Hier legt das Panel die gewünschte Domain für den Caddy-Helfer ab.
    pub state_dir: std::path::PathBuf,
    /// Öffentliche IPs dieses Servers (vom Installer erkannt, für die DNS-Prüfung).
    pub public_ips: Vec<std::net::IpAddr>,
    /// Demo-Modus (PANEL_DEMO=true): schreibgeschützte Vorführung.
    pub demo: Option<crate::demo::DemoConfig>,
}

impl PanelConfig {
    pub fn from_env() -> Self {
        Self {
            // Standard: nur über HTTPS (Ausnahme: ausdrücklich per http:// betriebenes Test-Panel).
            secure_cookies: match std::env::var("PANEL_SECURE_COOKIES") {
                Ok(v) => v == "true",
                Err(_) => !std::env::var("PANEL_PUBLIC_URL").is_ok_and(|u| u.starts_with("http://")),
            },
            session_days: env_or("PANEL_SESSION_DAYS", "14").parse().unwrap_or(14),
            public_url_override: std::env::var("PANEL_PUBLIC_URL").ok().filter(|u| !u.is_empty()).map(|u| u.trim_end_matches('/').to_string()),
            state_dir: std::path::PathBuf::from(env_or("PANEL_STATE_DIR", "/var/lib/nexoforge-panel")),
            public_ips: env_or("PANEL_PUBLIC_IPS", "").split(',').filter_map(|s| s.trim().parse().ok()).collect(),
            demo: crate::demo::DemoConfig::from_env(),
        }
    }
}

impl AppState {
    pub async fn new(db: PgPool, web_dir: &str) -> Result<Self> {
        let tenant_id = ensure_default_tenant(&db).await?;
        let site = crate::site::Site::init(&db).await?;
        let index_html = std::fs::read_to_string(format!("{web_dir}/index.html")).ok().map(Arc::new);
        if index_html.is_none() {
            tracing::warn!("{web_dir}/index.html fehlt – Weboberfläche nicht verfügbar");
        }
        let mut state = Self {
            db,
            secrets: SecretBox::from_hex(&env_required("PANEL_APP_KEY")?)?,
            cfg: Arc::new(PanelConfig::from_env()),
            login_limiter: Default::default(),
            tenant_id,
            node_clients: Default::default(),
            site,
            branding: Default::default(),
            index_html,
            setup_sessions: Default::default(),
            api_rate: Default::default(),
            console_tickets: Default::default(),
            server_states: Default::default(),
            embed_origins: Default::default(),
            node_status: Default::default(),
            customer_login: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            node_by_id: Default::default(),
        };
        let cached = crate::branding::load(&state).await?;
        state.branding = Arc::new(std::sync::RwLock::new(cached));
        crate::embed::load_origins(&state).await;
        crate::apikey::load_customer_login(&state).await;
        Ok(state)
    }

    /// Client für einen Node aus der Datenbank (TLS mit gepinntem Zertifikat).
    pub async fn node(&self, node_id: Uuid) -> crate::error::ApiResult<NodeClient> {
        if let Some((at, client)) = self.node_by_id.lock().unwrap().get(&node_id) {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return Ok(client.clone());
            }
        }
        let client = self.node_uncached(node_id).await?;
        self.node_by_id.lock().unwrap().insert(node_id, (Instant::now(), client.clone()));
        Ok(client)
    }

    /// Node aus dem Cache werfen (nach Löschen/Neuverbinden).
    pub fn forget_node(&self, node_id: Uuid) {
        self.node_by_id.lock().unwrap().remove(&node_id);
        self.node_status.lock().unwrap().remove(&node_id);
    }

    async fn node_uncached(&self, node_id: Uuid) -> crate::error::ApiResult<NodeClient> {
        let row: Option<(String, String, Option<String>)> =
            sqlx::query_as("SELECT url, token_enc, tls_fingerprint FROM nodes WHERE id = $1 AND tenant_id = $2")
                .bind(node_id)
                .bind(self.tenant_id)
                .fetch_optional(&self.db)
                .await?;
        let (url, token_enc, fingerprint) = row.ok_or(crate::error::ApiError::NotFound)?;
        let key = format!("{node_id}|{url}|{}|{token_enc}", fingerprint.as_deref().unwrap_or(""));
        if let Some(client) = self.node_clients.lock().unwrap().get(&key) {
            return Ok(client.clone());
        }
        let client = NodeClient::new(url, self.secrets.decrypt(&token_enc)?, fingerprint.as_deref())?;
        let mut clients = self.node_clients.lock().unwrap();
        // Alte Verbindung desselben Nodes (Token/Adresse geändert) ersetzen statt behalten.
        let prefix = format!("{node_id}|");
        clients.retain(|k, _| !k.starts_with(&prefix));
        clients.insert(key, client.clone());
        drop(clients);
        Ok(client)
    }

    /// Zustand aller Server eines Nodes (`id`, `state`, `installed`, `stats`), höchstens 2 s alt.
    /// `None`, wenn der Node nicht (rechtzeitig) antwortet. Ein Ausfall wird 20 s gemerkt,
    /// damit Listen, Suche und Hintergrundjobs nicht jedes Mal erneut auf den Node warten.
    pub async fn node_status(&self, node_id: Uuid) -> Option<Arc<Vec<serde_json::Value>>> {
        const TTL: std::time::Duration = std::time::Duration::from_secs(2);
        const DOWN_TTL: std::time::Duration = std::time::Duration::from_secs(20);
        const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
        let cached = || -> Option<Option<Arc<Vec<serde_json::Value>>>> {
            let cache = self.node_status.lock().unwrap();
            let (at, v) = cache.get(&node_id)?;
            let ttl = if v.is_some() { TTL } else { DOWN_TTL };
            (at.elapsed() < ttl).then(|| v.clone())
        };
        if let Some(v) = cached() {
            return v;
        }
        // Nur eine Abfrage je Node gleichzeitig: Wer wartet, nimmt danach das frische Ergebnis
        // (sonst fragen bei vielen offenen Serverlisten alle zugleich den Node).
        let gate = NODE_STATUS_GATES.lock().unwrap().entry(node_id).or_default().clone();
        let _turn = gate.lock().await;
        if let Some(v) = cached() {
            return v;
        }
        let list = match self.node(node_id).await {
            Ok(node) => match tokio::time::timeout(TIMEOUT, node.get::<Vec<serde_json::Value>>("/api/status")).await {
                Ok(Ok(l)) => Some(l),
                Ok(Err(_)) => tokio::time::timeout(TIMEOUT, node.get("/api/servers")).await.ok().and_then(Result::ok), // ältere Nodes
                Err(_) => None,
            },
            Err(_) => None,
        };
        let list = list.map(Arc::new);
        let mut cache = self.node_status.lock().unwrap();
        cache.retain(|_, (at, _)| at.elapsed() < DOWN_TTL * 3);
        cache.insert(node_id, (Instant::now(), list.clone()));
        list
    }

    /// Kurzes Zeitlimit für Node-Abfragen aus Anfragen: Ein hängender Node blockiert die Seite höchstens 10 s.
    pub async fn node_quick<T: serde::de::DeserializeOwned>(&self, node_id: Uuid, path: &str) -> crate::error::ApiResult<T> {
        self.node_timed(node_id, path, std::time::Duration::from_secs(10)).await
    }

    /// GET an einen Node mit Zeitlimit. Ist der Node gerade als ausgefallen bekannt, sofort Fehler;
    /// läuft das Zeitlimit ab, wird er für 20 s als ausgefallen gemerkt.
    pub async fn node_timed<T: serde::de::DeserializeOwned>(&self, node_id: Uuid, path: &str, limit: std::time::Duration) -> crate::error::ApiResult<T> {
        if self.node_down(node_id) {
            return Err(crate::error::ApiError::Node("Node nicht erreichbar".into()));
        }
        let node = self.node(node_id).await?;
        match tokio::time::timeout(limit, node.get(path)).await {
            Ok(r) => r,
            Err(_) => {
                self.mark_node_down(node_id);
                Err(crate::error::ApiError::Node("Node antwortet nicht".into()))
            }
        }
    }

    /// Node ist in den letzten 20 s nicht erreichbar gewesen.
    pub fn node_down(&self, node_id: Uuid) -> bool {
        matches!(self.node_status.lock().unwrap().get(&node_id), Some((at, None)) if at.elapsed() < std::time::Duration::from_secs(20))
    }

    fn mark_node_down(&self, node_id: Uuid) {
        self.node_status.lock().unwrap().insert(node_id, (Instant::now(), None));
    }

    /// Teilt einem Node die Panel-Adresse und seine ID mit (für den Rückkanal, z. B. SFTP).
    pub async fn link_node(&self, node_id: Uuid) -> crate::error::ApiResult<()> {
        self.node(node_id).await?.put_json("/api/panel", &serde_json::json!({ "url": self.public_url(), "node_id": node_id })).await
    }

    /// Adresse des Panels für Nodes: feste Vorgabe oder https://<Domain>.
    pub fn public_url(&self) -> String {
        self.cfg.public_url_override.clone().unwrap_or_else(|| format!("https://{}", self.site.domain()))
    }

    pub async fn audit(&self, user_id: Option<Uuid>, server_id: Option<Uuid>, action: &str, mut details: serde_json::Value) {
        // Demo: keine IP-Adressen/Browser der Besucher speichern.
        if self.cfg.demo.is_some() {
            if let Some(o) = details.as_object_mut() {
                o.remove("ip");
                o.remove("user_agent");
            }
        }
        let res = sqlx::query("INSERT INTO audit_log (tenant_id, user_id, server_id, action, details) VALUES ($1, $2, $3, $4, $5)")
            .bind(self.tenant_id)
            .bind(user_id)
            .bind(server_id)
            .bind(action)
            .bind(details)
            .execute(&self.db)
            .await;
        if let Err(e) = res {
            tracing::error!("Audit-Log: {e}");
        }
    }
}

async fn ensure_default_tenant(db: &PgPool) -> Result<Uuid> {
    if let Some((id,)) = sqlx::query_as::<_, (Uuid,)>("SELECT id FROM tenants WHERE slug = 'default'").fetch_optional(db).await? {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO tenants (id, name, slug) VALUES ($1, 'Standard', 'default') ON CONFLICT (slug) DO NOTHING")
        .bind(id)
        .execute(db)
        .await?;
    let (id,): (Uuid,) = sqlx::query_as("SELECT id FROM tenants WHERE slug = 'default'").fetch_one(db).await?;
    Ok(id)
}

/// Je Node eine Sperre für die Statusabfrage (siehe `AppState::node_status`).
static NODE_STATUS_GATES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
    std::sync::LazyLock::new(Default::default);
