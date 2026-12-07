//! Konfiguration des Node-Daemons (über Umgebungsvariablen / .env).

use anyhow::{bail, Context, Result};
use nexo_common::{env_or, env_required};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    Bridge,
    Host,
}

#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub bind: String,
    /// Gemeinsames Geheimnis zwischen Panel und Node.
    pub token: String,
    pub data_root: PathBuf,
    pub crun: PathBuf,
    /// Erste UID/GID für Gameserver. Jeder Server bekommt eine eigene UID (Basis + n),
    /// damit sich Server auch bei einem Ausbruch nicht gegenseitig lesen können.
    pub uid_base: u32,
    /// Netzwerkmodus: `bridge` (isoliert, Standard) oder `host` (nur für vertrauenswürdige Server).
    pub network_mode: NetworkMode,
    /// Subnetz der Server-Bridge (IPv4, /16).
    pub bridge_subnet: String,
    pub timezone: String,
    /// Sekunden, die ein Server zum sauberen Beenden bekommt, bevor er gekillt wird.
    pub stop_timeout_secs: u64,
    /// HTTPS für die Node-API (Standard an; `NODE_TLS=off` nur für lokale Entwicklung).
    pub tls: bool,
    pub tls_dir: PathBuf,
    /// SFTP-Adresse (`off` = deaktiviert).
    pub sftp_bind: String,
    /// Vorführ-Node (`NODE_DEMO=true`): Server starten nur eine Attrappe ohne Spiel und ohne
    /// offenen Port – die Konsole zeigt die letzte echte Ausgabe, verbinden kann sich niemand.
    pub demo: bool,
}

impl NodeConfig {
    pub fn from_env() -> Result<Self> {
        let token = env_required("NODE_TOKEN")?;
        if token.len() < 32 {
            bail!("NODE_TOKEN muss mindestens 32 Zeichen lang sein");
        }
        let uid_base: u32 = env_or("NODE_UID_BASE", "3000000")
            .parse()
            .context("NODE_UID_BASE")?;
        if uid_base < 100_000 {
            bail!("NODE_UID_BASE muss >= 100000 sein (Kollision mit Systembenutzern)");
        }
        let network_mode = match env_or("NODE_NETWORK_MODE", "bridge").as_str() {
            "bridge" => NetworkMode::Bridge,
            "host" => NetworkMode::Host,
            other => bail!("NODE_NETWORK_MODE {other:?} unbekannt (bridge|host)"),
        };
        let timezone = std::fs::read_to_string("/etc/timezone")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "UTC".into());
        Ok(Self {
            bind: env_or("NODE_BIND", "0.0.0.0:8443"),
            token,
            data_root: PathBuf::from(env_or("NODE_DATA_ROOT", "/var/lib/nexoforge")),
            crun: PathBuf::from(env_or("NODE_CRUN", "/usr/bin/crun")),
            uid_base,
            network_mode,
            bridge_subnet: env_or("NODE_BRIDGE_SUBNET", "10.88.0.0/16"),
            timezone: env_or("NODE_TIMEZONE", &timezone),
            stop_timeout_secs: env_or("NODE_STOP_TIMEOUT", "60").parse().unwrap_or(60),
            tls: env_or("NODE_TLS", "on") != "off",
            tls_dir: PathBuf::from(env_or("NODE_TLS_DIR", "/etc/nexoforge/node-tls")),
            sftp_bind: env_or("NODE_SFTP_BIND", "0.0.0.0:2022"),
            demo: env_or("NODE_DEMO", "false") == "true",
        })
    }
}
