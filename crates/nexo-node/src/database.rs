//! MariaDB für Kunden-Datenbanken direkt auf dem Node (gleicher Server wie die Gameserver:
//! keine Latenz, kein Traffic übers Netz).
//!
//! Eingerichtet wird sie vom Installationsskript (`install.sh mariadb`, aus dem signierten
//! Release-Paket) – entweder schon bei der Node-Installation oder per Knopfdruck im Panel.
//! Das Skript legt ein Verwaltungskonto an, das nur von der IP des Panels aus funktioniert,
//! und schreibt die Zugangsdaten nach `mariadb.json` (nur root lesbar). Das Panel holt sie
//! über die (authentifizierte) Node-API und trägt den Node als Datenbank-Server ein.

use serde_json::{json, Value};
use std::path::Path;

pub const CONFIG_FILE: &str = "mariadb.json";
const UNIT: &str = "nexoforge-node-mariadb";
const LOG: &str = "/var/log/nexoforge-mariadb.log";

async fn running() -> bool {
    tokio::process::Command::new("systemctl")
        .args(["is-active", "--quiet", UNIT])
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// Stand der Einrichtung inkl. Zugangsdaten des Panel-Kontos (nur fürs Panel).
pub async fn status(data_root: &Path) -> Value {
    let cfg: Option<Value> = tokio::fs::read(data_root.join(CONFIG_FILE))
        .await
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let log = tokio::fs::read(LOG).await.ok().map(|b| {
        crate::api::strip_ansi(&String::from_utf8_lossy(
            &b[b.len().saturating_sub(6 * 1024)..],
        ))
    });
    let running = running().await;
    let last_success = log.as_deref().and_then(|t| {
        t.lines()
            .rev()
            .find_map(|l| l.strip_prefix("NEXOFORGE_MARIADB_DONE"))
            .map(|c| c.trim() == "0")
    });
    json!({
        "installed": cfg.is_some(),
        "running": running,
        "last_success": if running { None } else { last_success },
        "log": log,
        "config": cfg,
    })
}

/// Einrichtung starten (eigene systemd-Unit: läuft weiter, auch wenn der Daemon neu startet).
/// `panel_ip`: Adresse, von der das Panel sich verbindet (aus der Verbindung zur Node-API).
pub async fn start(
    script: &str,
    panel_ip: std::net::IpAddr,
    tls_host: Option<&str>,
) -> Result<(), String> {
    // Nur Buchstaben, Ziffern, `.`, `-`, `:` – sicher in der Befehlszeile.
    let tls_host = tls_host.filter(|h| {
        !h.is_empty()
            && h.len() <= 253
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
    });
    if !Path::new(script).exists() {
        return Err(
            "Node wurde nicht mit dem Installer eingerichtet – MariaDB bitte manuell einrichten"
                .into(),
        );
    }
    if running().await {
        return Err("Die Einrichtung läuft bereits".into());
    }
    let ip = panel_ip.to_canonical();
    // Panel auf demselben Server verbindet sich über 127.0.0.1 (auch wenn es per ::1 kam).
    let ip = if ip.is_loopback() {
        "127.0.0.1".to_string()
    } else {
        ip.to_string()
    };
    let dry = if nexo_common::env_or("NODE_DB_DRYRUN", "") == "1" {
        "NEXO_MARIADB_DRYRUN=1 "
    } else {
        ""
    };
    let data = nexo_common::env_or("NODE_DATA_ROOT", "/var/lib/nexoforge");
    if !data.starts_with('/')
        || !data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        return Err("Ungültiges Datenverzeichnis".into());
    }
    // `ip` ist eine geparste IP-Adresse (nur Ziffern, Hex, `.` und `:`) – sicher in der Befehlszeile.
    let tls = tls_host
        .map(|h| format!(" --tls-host {h}"))
        .unwrap_or_default();
    let cmd = format!("{dry}NEXO_DATA_ROOT={data} /bin/bash {script} mariadb --panel-ip {ip}{tls}; echo \"NEXOFORGE_MARIADB_DONE $?\"");
    let out = tokio::process::Command::new("systemd-run")
        .args([
            &format!("--unit={UNIT}"),
            "--collect",
            "--quiet",
            "--property=TimeoutStartSec=20min",
            &format!("--property=StandardOutput=truncate:{LOG}"),
            "--property=StandardError=inherit",
            "/bin/sh",
            "-c",
            &cmd,
        ])
        .output()
        .await
        .map_err(|e| format!("Einrichtung konnte nicht gestartet werden: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Einrichtung konnte nicht gestartet werden: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    tracing::info!("MariaDB-Einrichtung gestartet (Panel-Konto für {ip})");
    Ok(())
}
