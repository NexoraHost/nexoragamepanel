//! Updates per Knopfdruck – für Panel und Nodes.
//!
//! Das Panel läuft ohne Root-Rechte und kann sich nicht selbst ersetzen. Es legt nur eine
//! Anfrage-Datei ab (`state/update.request`); eine vom Installer eingerichtete systemd-Path-Unit
//! startet daraufhin als root das mitgelieferte Installationsskript im Update-Modus. Das lädt
//! ausschließlich das neueste *signierte* Release von GitHub (Signatur + Prüfsummen) –
//! die Anfrage selbst enthält keine Parameter, über die sich etwas einschleusen ließe.
//! Nodes laufen als root und starten das Update selbst (siehe Node-API `/api/system/update`).

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, time::SystemTime};
use uuid::Uuid;

/// Vom Installer angelegte Path-Unit – ohne sie ist kein Update per Knopfdruck möglich
/// (z. B. Entwicklungs- oder Handinstallationen).
const HELPER_UNIT: &str = "/etc/systemd/system/nexoforge-update.path";
/// Schlusszeile, die der Root-Helfer nach dem Update ins Protokoll schreibt (mit Exit-Code).
const DONE_MARKER: &str = "NEXOFORGE_UPDATE_DONE";
const LOG_TAIL: u64 = 6 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/update", get(status).post(start))
        .route("/api/admin/nodes/{id}/update", get(node_status).post(node_start))
}

fn state_file(s: &AppState, name: &str) -> PathBuf {
    s.cfg.state_dir.join("state").join(name)
}

/// Neueste veröffentlichte Version (Manifest des neuesten GitHub-Releases; 30 Minuten
/// zwischengespeichert, `force` fragt sofort neu). Nur zur Anzeige – installiert wird
/// ausschließlich nach Signaturprüfung durch das Installationsskript.
pub async fn latest_release(force: bool) -> Option<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if !force {
        if let Some((at, v)) = &*CACHE.lock().unwrap() {
            if at.elapsed() < Duration::from_secs(1800) {
                return v.clone();
            }
        }
    }
    let http = HTTP.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("NexoraGamePanel/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("HTTP-Client")
    });
    let version = async {
        let v: Value = http.get(nexo_common::release_url("manifest.json")).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
        v.get("version")?.as_str().filter(|v| v.len() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))).map(str::to_string)
    }
    .await;
    *CACHE.lock().unwrap() = Some((Instant::now(), version.clone()));
    version
}

/// Vergleicht Versionen wie „0.1.10“ numerisch (Zusätze wie „-rc1“ werden ignoriert).
pub fn newer(latest: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parse(latest) > parse(current)
}

/// Letzte Zeilen eines Protokolls, ohne Farbcodes.
pub fn tail(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL))).ok()?;
    let mut buf = Vec::new();
    f.take(LOG_TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let ansi = regex::Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").ok()?;
    Some(ansi.replace_all(&text, "").into_owned())
}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[derive(Deserialize)]
struct StatusQuery {
    /// `refresh=1`: neueste Version sofort bei GitHub abfragen.
    refresh: Option<u8>,
}

/// Läuft gerade ein Panel-Update? Angefragt, aber noch keine abgeschlossene Ausgabe danach.
fn panel_update_state(s: &AppState) -> (bool, Option<bool>, Option<String>) {
    update_state(&state_file(s, "update.request"), &state_file(s, "update.log"))
}

/// (läuft, letztes Ergebnis, Protokoll) aus Anfrage-Datei und Protokoll des Root-Helfers.
fn update_state(req: &std::path::Path, log: &std::path::Path) -> (bool, Option<bool>, Option<String>) {
    let text = tail(log);
    let finished = text.as_deref().and_then(|t| t.lines().rev().find_map(|l| l.strip_prefix(DONE_MARKER)).map(|code| code.trim() == "0"));
    let running = match (mtime(req), mtime(log)) {
        (Some(_), None) => true,
        // Anfrage jünger als das Protokoll → Helfer hat noch nicht begonnen; sonst läuft er,
        // bis die Schlusszeile im Protokoll steht.
        (Some(r), Some(l)) => r > l || finished.is_none(),
        _ => false,
    };
    // Hängt eine Anfrage länger als 20 Minuten, gilt sie als gescheitert (Knopf wieder frei).
    let stale = mtime(req).and_then(|r| r.elapsed().ok()).is_some_and(|e| e.as_secs() > 20 * 60);
    (running && !stale, if running { None } else { finished }, text)
}

async fn status(AdminUser(_): AdminUser, State(s): State<AppState>, Query(q): Query<StatusQuery>) -> ApiResult<Json<Value>> {
    let current = nexo_common::VERSION;
    let latest = latest_release(q.refresh == Some(1)).await;
    let (running, success, log) = panel_update_state(&s);
    Ok(Json(json!({
        "current": current,
        "latest": latest,
        "update_available": latest.as_deref().is_some_and(|l| newer(l, current)),
        "supported": std::path::Path::new(HELPER_UNIT).exists(),
        "running": running,
        "last_success": success,
        "log": log,
    })))
}

async fn start(AdminUser(admin): AdminUser, State(s): State<AppState>) -> ApiResult<(StatusCode, Json<Value>)> {
    if !std::path::Path::new(HELPER_UNIT).exists() {
        return Err(bad("Dieses Panel wurde nicht mit dem Installer eingerichtet – Update bitte manuell auf dem Server ausführen."));
    }
    if panel_update_state(&s).0 {
        return Err(ApiError::Conflict("Es läuft bereits ein Update".into()));
    }
    let latest = latest_release(true).await.ok_or_else(|| bad("GitHub nicht erreichbar – bitte später erneut versuchen"))?;
    if !newer(&latest, nexo_common::VERSION) {
        return Err(bad(format!("Das Panel ist bereits aktuell ({})", nexo_common::VERSION)));
    }
    let dir = s.cfg.state_dir.join("state");
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::Internal(e.into()))?;
    let tmp = dir.join("update.request.tmp");
    let body = json!({ "target": latest, "by": admin.username, "at": chrono::Utc::now() });
    std::fs::write(&tmp, body.to_string()).and_then(|_| std::fs::rename(&tmp, dir.join("update.request"))).map_err(|e| ApiError::Internal(e.into()))?;
    s.audit(Some(admin.id), None, "panel.update", json!({ "from": nexo_common::VERSION, "to": latest })).await;
    tracing::info!(from = nexo_common::VERSION, to = %latest, "Update angefordert");
    Ok((StatusCode::ACCEPTED, Json(json!({ "target": latest }))))
}

async fn node_status(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let node = s.node(id).await?;
    Ok(Json(node.get::<Value>("/api/system/update").await?))
}

async fn node_start(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    let node = s.node(id).await?;
    let sys: Value = node.get("/api/system").await?;
    let current = sys.get("version").and_then(Value::as_str).unwrap_or("0").to_string();
    let latest = latest_release(true).await.ok_or_else(|| bad("GitHub nicht erreichbar – bitte später erneut versuchen"))?;
    if !newer(&latest, &current) {
        return Err(bad(format!("Der Node ist bereits aktuell ({current})")));
    }
    node.post("/api/system/update", &json!({})).await?;
    s.audit(Some(admin.id), None, "node.update", json!({ "node": id, "from": current, "to": latest })).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "target": latest }))))
}

#[cfg(test)]
mod tests {
    use super::{newer, update_state};

    #[test]
    fn update_progress_from_files() {
        let dir = std::env::temp_dir().join(format!("nxf-upd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (req, log) = (dir.join("update.request"), dir.join("update.log"));
        assert_eq!(update_state(&req, &log), (false, None, None), "nie angefragt");
        std::fs::write(&req, "{}").unwrap();
        assert!(update_state(&req, &log).0, "angefragt, Helfer noch nicht gestartet");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&log, "\x1b[1m==>\x1b[0m Release laden\n").unwrap();
        let (running, result, text) = update_state(&req, &log);
        assert!(running && result.is_none());
        assert_eq!(text.as_deref(), Some("==> Release laden\n"), "Farbcodes entfernt");
        std::fs::write(&log, "fertig\nNEXOFORGE_UPDATE_DONE 0\n").unwrap();
        assert!(!update_state(&req, &log).0, "fertig");
        assert_eq!(update_state(&req, &log).1, Some(true));
        std::fs::write(&log, "Fehler\nNEXOFORGE_UPDATE_DONE 1\n").unwrap();
        assert_eq!(update_state(&req, &log).1, Some(false));
        // Neue Anfrage nach einem fertigen Lauf → wieder „läuft“.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&req, "{}").unwrap();
        assert!(update_state(&req, &log).0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn version_compare() {
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("0.2.0", "0.1.99"));
        assert!(newer("1.0.0", "0.9.9-rc1"));
        assert!(!newer("0.1.3", "0.1.3"));
        assert!(!newer("0.1.2", "0.1.3"));
    }
}
