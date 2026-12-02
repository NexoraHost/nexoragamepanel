//! Gemeinsame Typen und Hilfsfunktionen für alle NexoraGamePanel-Komponenten.

pub mod backupcrypt;
pub mod template;

pub const PRODUCT_NAME: &str = "NexoraGamePanel";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// GitHub-Repository mit Quellcode und Releases.
pub const REPOSITORY: &str = "nexorahost/nexoragamepanel";

/// Basisadresse der Releases (`…/releases`). Für eigene Builds/Forks per `NEXO_RELEASES_URL` änderbar.
pub fn releases_url() -> String {
    std::env::var("NEXO_RELEASES_URL")
        .ok()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| u.starts_with("https://"))
        .unwrap_or_else(|| format!("https://github.com/{REPOSITORY}/releases"))
}

/// Datei aus dem neuesten Release, z. B. `release_url("install.sh")`.
pub fn release_url(file: &str) -> String {
    format!("{}/latest/download/{file}", releases_url())
}

/// Initialisiert Logging über `RUST_LOG` (Standard: info).
pub fn init_tracing() {
    use tracing_subscriber::{fmt, EnvFilter};
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Logs auf stderr: stdout bleibt frei für Ausgaben von CLI-Befehlen (z. B. Einrichtungscode).
    fmt().with_env_filter(filter).with_writer(std::io::stderr).compact().init();
}

/// Lädt Variablen aus `NEXO_ENV_FILE` bzw. `./.env` (nur für Entwicklung; im Betrieb setzt
/// systemd die Variablen per `EnvironmentFile`). Bereits gesetzte Variablen haben Vorrang.
pub fn load_env() {
    // Im Betrieb (Release-Build) nur mit ausdrücklich gesetztem NEXO_ENV_FILE – sonst könnte
    // eine fremde `.env` im aktuellen Verzeichnis (z. B. /tmp) Einstellungen unterschieben.
    let path = match std::env::var("NEXO_ENV_FILE") {
        Ok(p) => p,
        Err(_) if cfg!(debug_assertions) => "./.env".into(),
        Err(_) => return,
    };
    let _ = dotenv_path(&path);
}

fn dotenv_path(path: &str) -> Option<()> {
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if std::env::var_os(k).is_none() {
                // SAFETY: wird beim Start aufgerufen, bevor Threads existieren.
                unsafe { std::env::set_var(k, v.trim()) };
            }
        }
    }
    Some(())
}

/// Liest eine Pflicht-Umgebungsvariable.
pub fn env_required(key: &str) -> anyhow::Result<String> {
    std::env::var(key).map_err(|_| anyhow::anyhow!("Umgebungsvariable {key} fehlt"))
}

/// Liest eine Umgebungsvariable mit Standardwert.
pub fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}
