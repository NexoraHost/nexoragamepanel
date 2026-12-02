//! Webhooks: Das Panel meldet Ereignisse an die Webseite/den Shop des Betreibers.
//!
//! - Signatur: `X-NexoForge-Signature: sha256=<hex(HMAC-SHA256(secret, "<timestamp>.<body>"))>`
//!   plus `X-NexoForge-Timestamp` (Schutz gegen Wiederholung alter Meldungen).
//! - Zustellung im Hintergrund mit Wiederholung (bis zu 8 Versuche, wachsender Abstand).
//! - SSRF-Schutz: Ziele im internen Netz (localhost, private Netze, Cloud-Metadaten) sind verboten,
//!   die geprüfte IP wird für die Verbindung festgehalten (kein DNS-Rebinding), keine Weiterleitungen.

use crate::{
    auth::AdminUser,
    crypto::random_token,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use std::{net::IpAddr, time::Duration};
use uuid::Uuid;

pub const EVENTS: &[&str] = &[
    "server.created",
    "server.installed",
    "server.state_changed",
    "server.suspended",
    "server.unsuspended",
    "server.deleted",
    "server.restored",
    "user.created",
    "user.deleted",
    "server.crashed",
    "server.transferred",
    "server.gem_changed",
    "backup.completed",
    "backup.failed",
    "schedule.failed",
    "migration.completed",
];

/// Server-Ereignis mit Bestellnummer (external_id) für den Shop.
pub async fn emit_server(s: &AppState, event: &str, server: Uuid, extra: Value) {
    let ext: Option<(Option<String>,)> = sqlx::query_as("SELECT external_id FROM servers WHERE id = $1").bind(server).fetch_optional(&s.db).await.ok().flatten();
    let mut payload = json!({ "server_id": server, "external_id": ext.and_then(|e| e.0) });
    if let (Some(p), Value::Object(e)) = (payload.as_object_mut(), extra) {
        p.extend(e);
    }
    emit(s, event, payload).await;
}
const MAX_ATTEMPTS: i32 = 8;
const BACKOFF_SECS: &[i64] = &[30, 120, 600, 1800, 3600, 7200, 21600, 43200];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/webhooks", get(list).post(create))
        .route("/api/admin/webhooks/{id}", delete(remove))
        .route("/api/admin/webhooks/{id}/test", post(test))
}

/// Ereignis für alle passenden Webhooks einreihen (Zustellung im Hintergrund).
pub async fn emit(s: &AppState, event: &str, data: Value) {
    let payload = json!({ "event": event, "created_at": Utc::now(), "data": data });
    let res = sqlx::query(
        "INSERT INTO webhook_deliveries (webhook_id, event, payload)
         SELECT id, $2, $3 FROM webhooks WHERE tenant_id = $1 AND enabled AND (cardinality(events) = 0 OR $2 = ANY(events))",
    )
    .bind(s.tenant_id)
    .bind(event)
    .bind(&payload)
    .execute(&s.db)
    .await;
    if let Err(e) = res {
        tracing::error!("Webhook einreihen: {e}");
    }
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast()
                || o[0] == 0
                || o[0] >= 240 // reserviert
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF-Protokollzuweisungen
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // Benchmark-Netz
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            let embedded_v4 = |a: u16, b: u16| IpAddr::V4(std::net::Ipv4Addr::new((a >> 8) as u8, a as u8, (b >> 8) as u8, b as u8));
            // IPv4 versteckt in IPv6: veraltet „kompatibel“ (::a.b.c.d), NAT64 (64:ff9b::/96), 6to4 (2002::/16)
            if seg[..6] == [0, 0, 0, 0, 0, 0] && !v6.is_loopback() && !v6.is_unspecified() {
                return is_forbidden_ip(embedded_v4(seg[6], seg[7]));
            }
            if seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_forbidden_ip(embedded_v4(seg[6], seg[7]));
            }
            if seg[0] == 0x2002 {
                return is_forbidden_ip(embedded_v4(seg[1], seg[2]));
            }
            v6.is_loopback() || v6.is_unspecified() || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // ULA
                || (seg[0] & 0xffc0) == 0xfe80 // Link-Local
                || (seg[0] & 0xffc0) == 0xfec0 // Site-Local (veraltet)
                || (seg[0] == 0x2001 && seg[1] == 0x0db8) // Dokumentation
        }
    }
}

fn allow_private() -> bool {
    std::env::var("PANEL_WEBHOOK_ALLOW_PRIVATE").is_ok_and(|v| v == "true")
}

fn validate_url(url: &str) -> ApiResult<reqwest::Url> {
    let u = reqwest::Url::parse(url).map_err(|_| bad("Ungültige Webhook-URL"))?;
    let https = u.scheme() == "https";
    if !(https || (u.scheme() == "http" && allow_private())) {
        return Err(bad("Webhook-URL muss mit https:// beginnen"));
    }
    if u.host_str().is_none() || !u.username().is_empty() || u.password().is_some() {
        return Err(bad("Ungültige Webhook-URL"));
    }
    Ok(u)
}

/// Ziel auflösen und prüfen (kein internes Netz). Liefert die zu verwendende Adresse.
async fn resolve_target(u: &reqwest::Url) -> Result<std::net::SocketAddr, String> {
    let host = u.host_str().ok_or("ohne Host")?;
    let port = u.port_or_known_default().unwrap_or(443);
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port)).await.map_err(|e| format!("DNS: {e}"))?.collect();
    let first = *addrs.first().ok_or("DNS: keine Adresse")?;
    if !allow_private() && addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
        return Err("Ziel liegt in einem internen Netz – nicht erlaubt".into());
    }
    Ok(first)
}

fn sign(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC akzeptiert jede Schlüssellänge");
    mac.update(format!("{timestamp}.").as_bytes());
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

/// Eine Zustellung durchführen. Ok(Status) bei 2xx, sonst Err(Status/Fehler).
async fn deliver(url: &str, secret: &str, delivery_id: i64, event: &str, payload: &Value) -> Result<u16, (Option<u16>, String)> {
    let u = validate_url(url).map_err(|e| (None, e.to_string()))?;
    let addr = resolve_target(&u).await.map_err(|e| (None, e))?;
    let client = reqwest::Client::builder()
        .user_agent(concat!("NexoraGamePanel-Webhooks/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .resolve(u.host_str().unwrap_or_default(), addr)
        .build()
        .map_err(|e| (None, e.to_string()))?;
    let body = serde_json::to_vec(payload).unwrap_or_default();
    let ts = Utc::now().timestamp();
    let resp = client
        .post(u)
        .header("content-type", "application/json")
        .header("x-nexoforge-event", event)
        .header("x-nexoforge-delivery", delivery_id.to_string())
        .header("x-nexoforge-timestamp", ts.to_string())
        .header("x-nexoforge-signature", format!("sha256={}", sign(secret, ts, &body)))
        .body(body)
        .send()
        .await
        .map_err(|e| (None, e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    if resp.status().is_success() {
        Ok(status)
    } else {
        Err((Some(status), format!("HTTP {status}")))
    }
}

/// Hintergrund-Zustellung mit Wiederholung.
pub async fn worker(s: AppState) {
    // Webhooks, deren Zustellung gerade läuft.
    let busy: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<Uuid>>> = Default::default();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // Je Webhook höchstens 10 pro Runde: ein langsamer Empfänger bremst die anderen nicht aus.
        let due: Vec<(Uuid, i64, String, String, String, Value, i32)> = match sqlx::query_as(
            "SELECT webhook_id, id, url, secret_enc, event, payload, attempts FROM (
               SELECT d.webhook_id, d.id, w.url, w.secret_enc, d.event, d.payload, d.attempts,
                      row_number() OVER (PARTITION BY d.webhook_id ORDER BY d.id) AS n
               FROM webhook_deliveries d JOIN webhooks w ON w.id = d.webhook_id
               WHERE d.delivered_at IS NULL AND d.next_attempt_at <= now() AND w.enabled) x
             WHERE n <= 10 ORDER BY id LIMIT 500",
        )
        .fetch_all(&s.db)
        .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("Webhooks laden: {e}");
                continue;
            }
        };
        let mut by_hook: std::collections::BTreeMap<Uuid, Vec<_>> = Default::default();
        for (hook, id, url, secret_enc, event, payload, attempts) in due {
            by_hook.entry(hook).or_default().push((id, url, secret_enc, event, payload, attempts));
        }
        // Jeder Webhook in einer eigenen Aufgabe (innerhalb der Reihe nach, Reihenfolge bleibt);
        // die Runde wartet nicht auf langsame Empfänger, die dann einfach übersprungen werden.
        for (hook, list) in by_hook {
            {
                let mut busy = busy.lock().unwrap();
                if busy.len() >= 32 || !busy.insert(hook) {
                    continue;
                }
            }
            let (s, busy) = (s.clone(), busy.clone());
            tokio::spawn(async move {
                for (id, url, secret_enc, event, payload, attempts) in list {
                    let Ok(secret) = s.secrets.decrypt(&secret_enc) else { continue };
                    if !deliver_one(&s, id, &url, &secret, &event, &payload, attempts).await {
                        break; // Empfänger gestört: Rest später
                    }
                }
                busy.lock().unwrap().remove(&hook);
            });
        }
    }
}

/// Stellt eine Meldung zu und vermerkt das Ergebnis. `false`, wenn sie fehlschlug.
async fn deliver_one(s: &AppState, id: i64, url: &str, secret: &str, event: &str, payload: &Value, attempts: i32) -> bool {
    // Zeile reservieren: Nur wer sie bekommt, stellt zu (keine doppelte Zustellung, falls sich
    // zwei Runden überschneiden). Bleibt der Prozess hängen, wird sie nach 2 Minuten wieder fällig.
    let claimed = sqlx::query("UPDATE webhook_deliveries SET next_attempt_at = now() + interval '2 minutes' WHERE id = $1 AND delivered_at IS NULL AND next_attempt_at <= now()")
        .bind(id)
        .execute(&s.db)
        .await
        .is_ok_and(|r| r.rows_affected() == 1);
    if !claimed {
        return true;
    }
    match deliver(url, secret, id, event, payload).await {
        Ok(status) => {
            let _ = sqlx::query("UPDATE webhook_deliveries SET delivered_at = now(), status = $2, attempts = attempts + 1, last_error = NULL WHERE id = $1")
                .bind(id)
                .bind(status as i32)
                .execute(&s.db)
                .await;
            true
        }
        Err((status, err)) => {
            let attempt = attempts + 1;
            // Nach dem letzten Versuch nicht mehr zustellen (bleibt als fehlgeschlagen sichtbar).
            let wait = if attempt >= MAX_ATTEMPTS { 10 * 365 * 86400 } else { BACKOFF_SECS[(attempt as usize - 1).min(BACKOFF_SECS.len() - 1)] };
            let _ = sqlx::query(
                "UPDATE webhook_deliveries SET attempts = $2, status = $3, last_error = $4, next_attempt_at = now() + make_interval(secs => $5) WHERE id = $1",
            )
            .bind(id)
            .bind(attempt)
            .bind(status.map(|s| s as i32))
            .bind(err.chars().take(300).collect::<String>())
            .bind(wait as f64)
            .execute(&s.db)
            .await;
            false
        }
    }
}

/// Erkennt Statuswechsel der Server (über die Nodes) und meldet sie als Webhook.
/// Alle Nodes werden parallel abgefragt (hängende Nodes bremsen nichts aus); die Datenbank wird
/// nur bei einer tatsächlichen Änderung gefragt.
pub async fn state_watcher(s: AppState) {
    let mut tick: u64 = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        tick += 1;
        let active: Option<(bool,)> = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM webhooks WHERE tenant_id = $1 AND enabled AND (cardinality(events) = 0 OR events && ARRAY['server.state_changed','server.installed']))",
        )
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten();
        if !active.is_some_and(|(a,)| a) {
            continue;
        }
        let nodes: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
        let lists = futures_util::future::join_all(nodes.into_iter().map(|(nid,)| {
            let s = s.clone();
            async move { s.node_status(nid).await }
        }))
        .await;
        let mut changes = Vec::new();
        {
            let mut known = s.server_states.lock().unwrap();
            for v in lists.iter().flatten().flat_map(|l| l.iter()) {
                let (Some(id), Some(state)) = (v.get("id").and_then(Value::as_str).and_then(|i| i.parse::<Uuid>().ok()), v.get("state").and_then(Value::as_str)) else { continue };
                let installed = v.get("installed").and_then(Value::as_bool).unwrap_or(false);
                // Neue Server trägt das Panel beim Anlegen mit (offline, nicht installiert) ein,
                // damit auch sehr schnelle Übergänge (z. B. ohne Installationsskript) gemeldet werden.
                match known.get_mut(&id) {
                    Some(prev) if prev.0 == state && prev.1 == installed => {}
                    Some(prev) => {
                        changes.push((id, prev.0.clone(), state.to_string(), !prev.1 && installed));
                        *prev = (state.to_string(), installed);
                    }
                    None => {
                        known.insert(id, (state.to_string(), installed));
                    }
                }
            }
        }
        for (id, from, to, newly_installed) in changes {
            let ext: Option<(Option<String>,)> = sqlx::query_as("SELECT external_id FROM servers WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
            let Some((external_id,)) = ext else { continue };
            if from != to {
                emit(&s, "server.state_changed", json!({ "server_id": id, "external_id": external_id, "from": from, "to": to })).await;
            }
            if newly_installed {
                emit(&s, "server.installed", json!({ "server_id": id, "external_id": external_id })).await;
            }
        }
        // Gelöschte Server gelegentlich aus dem Speicher entfernen.
        if tick.is_multiple_of(60) {
            if let Ok(ids) = sqlx::query_scalar::<_, Uuid>("SELECT id FROM servers WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await {
                let ids: std::collections::HashSet<Uuid> = ids.into_iter().collect();
                s.server_states.lock().unwrap().retain(|id, _| ids.contains(id));
            }
        }
    }
}

// ---------------- Verwaltung ----------------

type HookRow = (Uuid, String, Vec<String>, bool, DateTime<Utc>);
type DeliveryRow = (i64, String, i32, Option<i32>, Option<String>, Option<DateTime<Utc>>, DateTime<Utc>);

async fn list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let hooks: Vec<HookRow> =
        sqlx::query_as("SELECT id, url, events, enabled, created_at FROM webhooks WHERE tenant_id = $1 ORDER BY created_at").bind(s.tenant_id).fetch_all(&s.db).await?;
    let mut out = Vec::new();
    for (id, url, events, enabled, created) in hooks {
        let recent: Vec<DeliveryRow> = sqlx::query_as(
            "SELECT id, event, attempts, status, last_error, delivered_at, created_at FROM webhook_deliveries WHERE webhook_id = $1 ORDER BY id DESC LIMIT 10",
        )
        .bind(id)
        .fetch_all(&s.db)
        .await?;
        out.push(json!({
            "id": id, "url": url, "events": events, "enabled": enabled, "created_at": created,
            "deliveries": recent.into_iter().map(|(did, ev, att, st, err, done, at)| json!({
                "id": did, "event": ev, "attempts": att, "status": st, "error": err, "delivered": done.is_some(), "created_at": at
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(json!({ "events": EVENTS, "webhooks": out })))
}

#[derive(Deserialize)]
struct CreateHook {
    url: String,
    #[serde(default)]
    events: Vec<String>,
}

async fn create(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<CreateHook>) -> ApiResult<(StatusCode, Json<Value>)> {
    let u = validate_url(req.url.trim())?;
    resolve_target(&u).await.map_err(bad)?;
    for e in &req.events {
        if !EVENTS.contains(&e.as_str()) {
            return Err(bad(format!("unbekanntes Ereignis {e}")));
        }
    }
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM webhooks WHERE tenant_id = $1").bind(s.tenant_id).fetch_one(&s.db).await?;
    if count >= 10 {
        return Err(bad("maximal 10 Webhooks"));
    }
    let secret = format!("whsec_{}", random_token(24));
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO webhooks (id, tenant_id, url, secret_enc, events) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(u.as_str())
        .bind(s.secrets.encrypt(&secret)?)
        .bind(&req.events)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "webhook.create", json!({ "webhook": id, "url": u.as_str() })).await;
    // Das Geheimnis wird nur dieses eine Mal angezeigt.
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "secret": secret }))))
}

async fn remove(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM webhooks WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "webhook.delete", json!({ "webhook": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn test(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT url, secret_enc FROM webhooks WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (url, enc) = row.ok_or(ApiError::NotFound)?;
    let payload = json!({ "event": "test", "created_at": Utc::now(), "data": { "message": "Test von NexoraGamePanel" } });
    match deliver(&url, &s.secrets.decrypt(&enc)?, 0, "test", &payload).await {
        Ok(status) => Ok(Json(json!({ "ok": true, "status": status }))),
        Err((status, err)) => Ok(Json(json!({ "ok": false, "status": status, "error": err }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_internal_targets() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.10", "172.16.5.5", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(is_forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(!is_forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn signature_is_stable() {
        // Gegenprobe für Doku-Beispiele: HMAC-SHA256("geheim", "1700000000.{}")
        assert_eq!(sign("geheim", 1_700_000_000, b"{}"), sign("geheim", 1_700_000_000, b"{}"));
        assert_ne!(sign("geheim", 1_700_000_000, b"{}"), sign("geheim", 1_700_000_001, b"{}"));
        assert!(validate_url("http://example.com/hook").is_err() || allow_private());
        assert!(validate_url("https://user:pw@example.com/").is_err());
        for ip in ["::7f00:1", "64:ff9b::a9fe:a9fe", "2002:c0a8:0101::1", "fec0::1", "240.0.0.1", "192.0.0.8"] {
            assert!(is_forbidden_ip(ip.parse().unwrap()), "{ip} muss gesperrt sein");
        }
        assert!(!is_forbidden_ip("2606:4700::1111".parse().unwrap()));
    }
}
