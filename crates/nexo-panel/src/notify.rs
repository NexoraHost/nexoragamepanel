//! Benachrichtigungen per E-Mail und/oder Discord – jeder stellt selbst ein, worüber und wie
//! (pro Ereignis, Server einzeln stummschaltbar). Kunden: Abstürze, Backups, Speicher, Zeitpläne,
//! Ressourcen. Administratoren zusätzlich: Nodes, Umzüge, Backup der Panel-Datenbank.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/account/notifications", get(get_settings).put(put_settings)).route("/api/account/notifications/test", post(test))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    Crash,
    BackupFailed,
    BackupOk,
    DiskFull,
    ScheduleFailed,
    Resources,
    NodeOffline,
    NodeBack,
    TransferFailed,
    PanelBackupFailed,
    NodeDisk,
    Moved,
}

const ALL: &[Event] = &[
    Event::Crash,
    Event::BackupFailed,
    Event::BackupOk,
    Event::DiskFull,
    Event::ScheduleFailed,
    Event::Resources,
    Event::NodeOffline,
    Event::NodeBack,
    Event::TransferFailed,
    Event::PanelBackupFailed,
    Event::NodeDisk,
    Event::Moved,
];

impl Event {
    pub fn key(self) -> &'static str {
        match self {
            Event::Crash => "crash",
            Event::BackupFailed => "backup_failed",
            Event::BackupOk => "backup_ok",
            Event::DiskFull => "disk_full",
            Event::ScheduleFailed => "schedule_failed",
            Event::Resources => "resources",
            Event::NodeOffline => "node_offline",
            Event::NodeBack => "node_back",
            Event::TransferFailed => "transfer_failed",
            Event::PanelBackupFailed => "panel_backup_failed",
            Event::NodeDisk => "node_disk",
            Event::Moved => "server_moved",
        }
    }
    fn admin(self) -> bool {
        matches!(self, Event::NodeOffline | Event::NodeBack | Event::TransferFailed | Event::PanelBackupFailed | Event::NodeDisk)
    }
    fn default_on(self) -> bool {
        !matches!(self, Event::BackupOk | Event::Resources)
    }
    /// Höchstens so oft dieselbe Meldung (pro Empfänger und Server).
    fn every(self) -> Duration {
        match self {
            Event::DiskFull | Event::Resources | Event::NodeDisk => Duration::from_secs(24 * 3600),
            Event::NodeOffline | Event::NodeBack => Duration::from_secs(5 * 60),
            _ => Duration::from_secs(15 * 60),
        }
    }
    /// (Betreff, Text) in Deutsch oder Englisch; `{name}` wird ersetzt.
    fn text(self, en: bool) -> (&'static str, &'static str) {
        match (self, en) {
            // {title}/{detail} setzt der Wächter je nach Art (Absturz oder „von selbst beendet“).
            (Event::Crash, _) => ("{title}", "{detail}"),
            (Event::BackupFailed, false) => ("Backup von „{server}“ fehlgeschlagen", "Das Backup „{name}“ von „{server}“ ist fehlgeschlagen: {error}"),
            (Event::BackupFailed, true) => ("Backup of “{server}” failed", "The backup “{name}” of “{server}” failed: {error}"),
            (Event::BackupOk, false) => ("Backup von „{server}“ erstellt", "Das Backup „{name}“ von „{server}“ ist fertig ({size})."),
            (Event::BackupOk, true) => ("Backup of “{server}” created", "The backup “{name}” of “{server}” is complete ({size})."),
            (Event::DiskFull, false) => ("Speicher von „{server}“ fast voll", "Der Server „{server}“ belegt {used} von {limit}. Ist der Speicher voll, stoppt der Server – bitte alte Dateien löschen oder ein größeres Paket wählen."),
            (Event::DiskFull, true) => ("Storage of “{server}” almost full", "The server “{server}” uses {used} of {limit}. When storage is full the server stops – please delete old files or choose a bigger plan."),
            (Event::ScheduleFailed, false) => ("Zeitplan „{name}“ fehlgeschlagen", "Der Zeitplan „{name}“ auf „{server}“ hatte Fehler: {error}"),
            (Event::ScheduleFailed, true) => ("Schedule “{name}” failed", "The schedule “{name}” on “{server}” had errors: {error}"),
            (Event::Resources, false) => ("„{server}“ stößt an seine Grenzen", "Der Server „{server}“ nutzt seit einem Tag meist über 90 % seines Arbeitsspeichers. Ein größeres Paket sorgt für flüssigeres Spielen."),
            (Event::Resources, true) => ("“{server}” is hitting its limits", "The server “{server}” has mostly used more than 90 % of its memory for a day. A bigger plan keeps the game smooth."),
            (Event::NodeOffline, false) => ("Node „{node}“ nicht erreichbar", "Das Panel erreicht den Node „{node}“ seit über einer Minute nicht. Gameserver darauf sind für das Panel nicht steuerbar."),
            (Event::NodeOffline, true) => ("Node “{node}” unreachable", "The panel has not reached node “{node}” for over a minute. Game servers on it cannot be controlled."),
            (Event::NodeBack, false) => ("Node „{node}“ wieder erreichbar", "Der Node „{node}“ antwortet wieder."),
            (Event::NodeBack, true) => ("Node “{node}” is back", "Node “{node}” responds again."),
            (Event::TransferFailed, false) => ("Umzug von „{server}“ fehlgeschlagen", "Der Umzug von „{server}“ wurde abgebrochen, der Server bleibt auf dem alten Node: {error}"),
            (Event::TransferFailed, true) => ("Transfer of “{server}” failed", "The transfer of “{server}” was aborted, the server stays on the old node: {error}"),
            (Event::PanelBackupFailed, false) => ("Backup der Panel-Datenbank fehlgeschlagen", "Die Panel-Datenbank konnte nicht gesichert werden: {error}"),
            (Event::PanelBackupFailed, true) => ("Panel database backup failed", "The panel database could not be backed up: {error}"),
            (Event::NodeDisk, false) => ("Platte von Node „{node}“ fast voll", "Auf dem Node „{node}“ sind {used} von {total} belegt ({percent} %). Ist die Platte voll, können Server nicht mehr speichern und Backups schlagen fehl."),
            (Event::Moved, false) => ("„{server}“ ist umgezogen – neue Adresse", "Der Server „{server}“ läuft jetzt auf einem anderen Node. Neue Adresse zum Verbinden: {address}"),
            (Event::Moved, true) => ("“{server}” has moved – new address", "The server “{server}” now runs on a different node. New address to connect: {address}"),
            (Event::NodeDisk, true) => ("Disk of node “{node}” almost full", "Node “{node}” uses {used} of {total} ({percent} %). When the disk is full, servers can no longer save and backups fail."),
        }
    }
}

struct Prefs {
    email: bool,
    discord: Option<String>,
    events: Vec<String>,
    muted: Vec<Uuid>,
}

async fn prefs(s: &AppState, user: Uuid, is_admin: bool) -> ApiResult<(Prefs, bool)> {
    type Row = (bool, Option<String>, Vec<String>, Vec<Uuid>);
    let row: Option<Row> =
        sqlx::query_as("SELECT email, discord_url_enc, events, muted_servers FROM notification_settings WHERE user_id = $1").bind(user).fetch_optional(&s.db).await?;
    Ok(match row {
        Some((email, enc, events, muted)) => (Prefs { email, discord: enc.and_then(|e| s.secrets.decrypt(&e).ok()), events, muted }, true),
        None => (
            Prefs { email: true, discord: None, events: ALL.iter().filter(|e| e.default_on() && (is_admin || !e.admin())).map(|e| e.key().to_string()).collect(), muted: vec![] },
            false,
        ),
    })
}

static SENT: std::sync::LazyLock<Mutex<HashMap<String, Instant>>> = std::sync::LazyLock::new(Default::default);

fn english(s: &AppState) -> bool {
    s.branding.read().unwrap().settings.language == "en"
}

fn fill(t: &str, vars: &[(&str, &str)]) -> String {
    let mut out = t.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

pub fn discord_ok(url: &str) -> bool {
    ["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/", "https://ptb.discord.com/api/webhooks/", "https://canary.discord.com/api/webhooks/"]
        .iter()
        .any(|p| url.starts_with(p))
        && url.len() <= 300
        && !url.contains(char::is_whitespace)
}

#[allow(clippy::too_many_arguments)]
async fn deliver(s: &AppState, user: Uuid, email: &str, p: &Prefs, ev: Event, server: Option<Uuid>, vars: &[(&str, &str)], link: Option<String>) {
    let key = format!("{user}:{}:{}", ev.key(), server.map(|s| s.to_string()).unwrap_or_default());
    {
        let mut sent = SENT.lock().unwrap();
        if sent.get(&key).is_some_and(|t| t.elapsed() < ev.every()) {
            return;
        }
        sent.insert(key, Instant::now());
        if sent.len() > 10_000 {
            sent.retain(|_, t| t.elapsed() < Duration::from_secs(24 * 3600));
        }
    }
    let (subj, text) = ev.text(english(s));
    let subject = fill(subj, vars);
    let mut body = fill(text, vars);
    if let Some(l) = &link {
        body.push_str(&format!("\n\n{l}"));
    }
    if p.email && !email.is_empty() && crate::mail::config(s).await.is_some() {
        crate::mail::send_later(s, email.to_string(), subject.clone(), body.clone());
    }
    if let Some(url) = p.discord.clone().filter(|u| discord_ok(u)) {
        let brand = crate::mail::brand(s);
        let color = if matches!(ev, Event::BackupOk | Event::NodeBack) { 0x4ade80 } else if matches!(ev, Event::DiskFull | Event::Resources | Event::NodeDisk) { 0xfacc15 } else { 0xf87171 };
        let payload = json!({ "username": brand, "embeds": [{ "title": subject, "description": body.chars().take(3900).collect::<String>(), "color": color, "url": link }] });
        tokio::spawn(async move {
            let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build();
            if let Ok(c) = client {
                if let Err(e) = c.post(&url).json(&payload).send().await {
                    tracing::warn!("Discord-Benachrichtigung: {e}");
                }
            }
        });
    }
}

/// Ereignis eines Servers: an Besitzer (Standard-Einstellungen) und Unterbenutzer (nur wenn sie es eingestellt haben).
pub async fn server_event(s: &AppState, server: Uuid, ev: Event, extra: &[(&str, &str)]) {
    let row: Option<(String, Uuid)> = sqlx::query_as("SELECT name, owner_id FROM servers WHERE id = $1").bind(server).fetch_optional(&s.db).await.ok().flatten();
    let Some((name, owner)) = row else { return };
    let users: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.email, u.id = $2 FROM users u WHERE NOT u.disabled AND (u.id = $2 OR u.id IN (SELECT user_id FROM server_users WHERE server_id = $1))",
    )
    .bind(server)
    .bind(owner)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    // Erst die Zusatzwerte, dann der Name – Zusatztexte dürfen {server} enthalten.
    let mut vars: Vec<(&str, &str)> = extra.to_vec();
    vars.push(("server", name.as_str()));
    let link = Some(format!("{}/server/{server}", s.public_url()));
    for (uid, email, is_owner) in users {
        let Ok((p, explicit)) = prefs(s, uid, false).await else { continue };
        if (!is_owner && !explicit) || !p.events.iter().any(|e| e == ev.key()) || p.muted.contains(&server) {
            continue;
        }
        deliver(s, uid, &email, &p, ev, Some(server), &vars, link.clone()).await;
    }
}

/// Ereignis für Administratoren.
/// `scope` (z. B. Node-ID) trennt die Drosselung: Ausfall von Node B wird nicht durch Node A verschluckt.
pub async fn admin_event(s: &AppState, ev: Event, scope: Option<Uuid>, vars: &[(&str, &str)]) {
    let admins: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, email FROM users WHERE tenant_id = $1 AND is_admin AND NOT disabled").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
    for (uid, email) in admins {
        let Ok((p, _)) = prefs(s, uid, true).await else { continue };
        if p.events.iter().any(|e| e == ev.key()) {
            deliver(s, uid, &email, &p, ev, scope, vars, Some(format!("{}/admin", s.public_url()))).await;
        }
    }
}

// ---------------- Überwachung: Abstürze, Speicher, Nodes ----------------

pub async fn watcher(s: AppState) {
    let mut seen: HashMap<Uuid, i64> = HashMap::new();
    let mut offline: HashMap<Uuid, u32> = HashMap::new();
    // Letzte „Speicher fast voll“-Prüfung je Server: nicht alle 30 s die Datenbank fragen,
    // wenn die Meldung ohnehin gedrosselt wäre.
    let mut disk_checked: HashMap<Uuid, Instant> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        disk_checked.retain(|_, t| t.elapsed() < Event::DiskFull.every());
        // Gelöschte Server vergessen (nur Server, die in dieser Runde gemeldet werden, bleiben).
        let mut present: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
        let mut complete = true;
        let nodes: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
        for (nid, nname) in nodes {
            let Some(list) = s.node_status(nid).await else {
                complete = false;
                let n = offline.entry(nid).or_insert(0);
                *n += 1;
                if *n == 3 {
                    admin_event(&s, Event::NodeOffline, Some(nid), &[("node", nname.as_str())]).await;
                }
                continue;
            };
            if offline.remove(&nid).is_some_and(|n| n >= 3) {
                admin_event(&s, Event::NodeBack, Some(nid), &[("node", nname.as_str())]).await;
            }
            for v in list.iter() {
                let Some(id) = v.get("id").and_then(Value::as_str).and_then(|i| i.parse::<Uuid>().ok()) else { continue };
                present.insert(id);
                // 0 = noch nie beendet. Erstes Sehen nach dem Panel-Start = nur merken (kein alter Absturz).
                let at = v.pointer("/last_exit/at").and_then(Value::as_i64).unwrap_or(0);
                let prev = seen.insert(id, at);
                // „selfstop“ zählt mit: Viele Images (z. B. Pterodactyl-Yolks) geben bei Abstürzen Exit-Code 0 weiter.
                // Der Stopp-Befehl aus Panel oder Konsole gilt als gewollt und meldet nichts.
                let kind = v.pointer("/last_exit/kind").and_then(Value::as_str).unwrap_or("");
                if at != 0 && prev.is_some_and(|p| p != at) && matches!(kind, "crash" | "selfstop") {
                    let (title, detail) = crash_text(english(&s), kind == "crash");
                    server_event(&s, id, Event::Crash, &[("title", title), ("detail", detail)]).await;
                    crate::webhooks::emit_server(&s, "server.crashed", id, json!({ "at": at, "kind": kind })).await;
                }
                let used = v.pointer("/disk/used_bytes").and_then(Value::as_u64).unwrap_or(0);
                let limit = v.pointer("/disk/limit_bytes").and_then(Value::as_u64).unwrap_or(0);
                if limit > 0 && used * 10 >= limit * 9 && !disk_checked.contains_key(&id) {
                    disk_checked.insert(id, Instant::now());
                    let (u, l) = (fmt_bytes(used), fmt_bytes(limit));
                    server_event(&s, id, Event::DiskFull, &[("used", u.as_str()), ("limit", l.as_str())]).await;
                }
            }
        }
        // Nur aufräumen, wenn alle Nodes geantwortet haben (sonst gingen Absturz-Zeitpunkte verloren).
        if complete {
            seen.retain(|id, _| present.contains(id));
        }
    }
}

fn crash_text(en: bool, hard: bool) -> (&'static str, &'static str) {
    match (en, hard) {
        (false, true) => ("„{server}“ ist abgestürzt", "Der Server „{server}“ wurde unerwartet beendet. Was passiert ist, steht im Panel unter „Konsole“ (Absturz-Erklärung)."),
        (true, true) => ("“{server}” crashed", "The server “{server}” stopped unexpectedly. The console in the panel explains what happened."),
        (false, false) => ("„{server}“ hat sich beendet", "Der Server „{server}“ hat sich ohne Stopp aus dem Panel beendet – meist ein Absturz (oder /stop im Spiel). Was passiert ist, steht im Panel unter „Konsole“."),
        (true, false) => ("“{server}” has stopped", "The server “{server}” stopped without a stop from the panel – usually a crash (or /stop in game). The console in the panel shows what happened."),
    }
}

pub fn fmt_bytes(b: u64) -> String {
    let gb = b as f64 / 1073741824.0;
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{} MB", b >> 20) }
}

// ---------------- Einstellungen ----------------

async fn get_settings(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    if user.username.starts_with("api:") {
        return Err(ApiError::Forbidden);
    }
    let (p, _) = prefs(&s, user.id, user.is_admin).await?;
    Ok(Json(json!({
        "email": p.email, "discord": p.discord.is_some(), "events": p.events, "muted_servers": p.muted,
        "available": ALL.iter().filter(|e| user.is_admin || !e.admin()).map(|e| json!({ "key": e.key(), "admin": e.admin(), "default": e.default_on() })).collect::<Vec<_>>(),
        "mail_configured": crate::mail::config(&s).await.is_some(),
    })))
}

#[derive(Deserialize)]
struct SettingsReq {
    email: bool,
    /// Fehlt = unverändert, leer = entfernen
    #[serde(default)]
    discord_url: Option<String>,
    events: Vec<String>,
    #[serde(default)]
    muted_servers: Vec<Uuid>,
}

async fn put_settings(user: CurrentUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    if user.username.starts_with("api:") {
        return Err(ApiError::Forbidden);
    }
    let allowed: Vec<&str> = ALL.iter().filter(|e| user.is_admin || !e.admin()).map(|e| e.key()).collect();
    if r.events.iter().any(|e| !allowed.contains(&e.as_str())) || r.events.len() > 20 || r.muted_servers.len() > 500 {
        return Err(bad("Unbekanntes Ereignis"));
    }
    let discord = match r.discord_url.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(u) if discord_ok(u) => Some(Some(s.secrets.encrypt(u)?)),
        Some(_) => return Err(bad("Bitte eine Discord-Webhook-Adresse angeben (https://discord.com/api/webhooks/…)")),
    };
    sqlx::query(
        "INSERT INTO notification_settings (user_id, email, discord_url_enc, events, muted_servers) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id) DO UPDATE SET email = $2, discord_url_enc = CASE WHEN $6 THEN $3 ELSE notification_settings.discord_url_enc END,
             events = $4, muted_servers = $5, updated_at = now()",
    )
    .bind(user.id)
    .bind(r.email)
    .bind(discord.clone().flatten())
    .bind(&r.events)
    .bind(&r.muted_servers)
    .bind(discord.is_some())
    .execute(&s.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let (p, _) = prefs(&s, user.id, user.is_admin).await?;
    let brand = crate::mail::brand(&s);
    let (subject, text) = if english(&s) {
        (format!("Test notification from {brand}"), "Notifications work. You choose what you are told about under “My account”.".to_string())
    } else {
        (format!("Test-Benachrichtigung von {brand}"), "Benachrichtigungen funktionieren. Worüber du informiert wirst, stellst du unter „Mein Konto“ ein.".to_string())
    };
    let mut channels = Vec::new();
    if p.email && !user.email.is_empty() && crate::mail::config(&s).await.is_some() {
        crate::mail::send(&s, &user.email, &subject, &text).await.map_err(|e| ApiError::Node(format!("E-Mail: {e:#}")))?;
        channels.push("email");
    }
    if let Some(url) = p.discord.filter(|u| discord_ok(u)) {
        let resp = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().map_err(anyhow::Error::from)?.post(&url).timeout(Duration::from_secs(10)).json(&json!({ "username": brand, "embeds": [{ "title": subject, "description": text, "color": 0x6c8cff }] })).send().await;
        match resp {
            Ok(r) if r.status().is_success() => channels.push("discord"),
            Ok(r) => return Err(ApiError::Node(format!("Discord antwortet {}", r.status()))),
            Err(e) => return Err(ApiError::Node(format!("Discord: {e}"))),
        }
    }
    if channels.is_empty() {
        return Err(bad("Kein Kanal eingerichtet (E-Mail-Versand des Anbieters oder Discord-Webhook)"));
    }
    Ok(Json(json!({ "sent": channels })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_and_texts() {
        assert!(discord_ok("https://discord.com/api/webhooks/123/abc"));
        assert!(!discord_ok("https://evil.example/api/webhooks/1") && !discord_ok("http://discord.com/api/webhooks/1") && !discord_ok("https://discord.com.evil.io/api/webhooks/1"));
        for e in ALL {
            let (a, b) = e.text(false);
            let (c, d) = e.text(true);
            assert!(!a.is_empty() && !b.is_empty() && !c.is_empty() && !d.is_empty());
        }
        assert_eq!(fill("„{server}“ ist {x}", &[("server", "Survival"), ("x", "weg")]), "„Survival“ ist weg");
        assert_eq!(fmt_bytes(2 * 1073741824), "2.0 GB");
    }
}
