//! API-Schlüssel für Webseiten und Shops.
//!
//! Ein API-Schlüssel wirkt wie ein Administrator, nutzt aber exakt dieselben Endpunkte und
//! Prüfungen wie die Weboberfläche – es gibt keinen zweiten Weg, auf dem eine Prüfung fehlen
//! könnte. Zusätzlich gilt:
//! - Schlüssel dürfen keine anderen Schlüssel, Zugangsdaten oder Sicherheitseinstellungen verwalten.
//! - Optional nur lesend und/oder nur von bestimmten IPs.
//! - Im Panel liegt nur der SHA-256 des Schlüssels.

use crate::{
    auth::{AdminUser, CurrentUser},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::{Method, StatusCode},
    routing::{delete, get},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{net::IpAddr, time::Instant};
use uuid::Uuid;

pub const KEY_PREFIX: &str = "nxf_";
const RATE_PER_MINUTE: u32 = 1200;


/// Endpunkte, die API-Schlüssel nie aufrufen dürfen.
/// Alles, was Zugangsdaten, Sicherungen, Updates oder sicherheitsrelevante Einstellungen betrifft,
/// bleibt angemeldeten Administratoren vorbehalten – ein gestohlener Shop-Schlüssel kann so weder
/// den Datenbank-Dump umleiten noch E-Mails (Passwort-Links) über einen fremden Server schicken.
fn forbidden_for_keys(path: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "/api/admin/api-keys", "/api/admin/settings", "/api/admin/branding", "/api/auth/", "/api/setup",
        "/api/admin/backup-storage", "/api/admin/db-backups", "/api/admin/mail", "/api/admin/security", "/api/admin/update",
        "/api/admin/migrate", "/api/admin/addons", "/api/admin/sleep", "/api/admin/upgrade-url", "/api/admin/announcements",
        "/api/admin/database-hosts", "/api/admin/privacy", "/api/admin/trash/settings", "/api/account",
        // Webhooks: ein gestohlener Schlüssel könnte sonst Ereignisse an sich umleiten oder die
        // Benachrichtigungen des Shops löschen.
        "/api/admin/webhooks",
        // Beitritts-Link für neue Nodes: sonst ließe sich ein fremder Node unterschieben.
        "/api/admin/nodes/join-token",
    ];
    // Node-Updates: /api/admin/nodes/{id}/update
    PREFIXES.iter().any(|p| path.starts_with(p)) || (path.starts_with("/api/admin/nodes/") && path.ends_with("/update"))
}

/// Neuen Node per Adresse + Token eintragen (POST /api/admin/nodes) – nur in der Weboberfläche.
/// Gems ändern/importieren ebenso: Startbefehl und Installationsskript laufen in jedem Server
/// dieses Gems – ein gestohlener Shop-Schlüssel käme so an alle Kundendaten.
/// Lesen bleibt erlaubt (WHMCS listet die Gems). Dazu Datenbank-Zugang eines Nodes.
/// Umzüge (`/api/admin/servers/{id}/transfer`) sind erlaubt, aber nur mit `cpu_class` – einen
/// bestimmten Ziel-Node (`node_id`) wählen nur Admins in der Weboberfläche (siehe transfer.rs).
fn forbidden_method_for_keys(method: &Method, path: &str) -> bool {
    let p = path.trim_end_matches('/');
    let writes = !matches!(*method, Method::GET | Method::HEAD);
    (*method == Method::POST && p == "/api/admin/nodes")
        || (writes && (p.starts_with("/api/admin/templates") || p.starts_with("/api/admin/gem-catalog")))
        || (p.starts_with("/api/admin/nodes/") && p.ends_with("/database"))
}

type KeyListRow = (Uuid, String, String, bool, Vec<String>, Option<DateTime<Utc>>, DateTime<Utc>);

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: Uuid,
    name: String,
    read_only: bool,
    allowed_ips: Vec<String>,
    created_by: Option<Uuid>,
    last_used_at: Option<DateTime<Utc>>,
}

/// Anmeldung per `Authorization: Bearer nxf_…` (wird vom `CurrentUser`-Extractor aufgerufen).
pub async fn authenticate(s: &AppState, token: &str, method: &Method, path: &str, ip: Option<IpAddr>) -> ApiResult<CurrentUser> {
    // Nur gültig, solange der Ersteller noch aktiver Admin ist (gesperrte/herabgestufte Admins
    // nehmen ihre Schlüssel mit).
    let key: Option<KeyRow> = sqlx::query_as(
        "SELECT k.id, k.name, k.read_only, k.allowed_ips, k.created_by, k.last_used_at FROM api_keys k
         JOIN users u ON u.id = k.created_by AND u.is_admin AND NOT u.disabled
         WHERE k.key_hash = $1 AND k.tenant_id = $2",
    )
        .bind(sha256_hex(token))
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let key = key.ok_or(ApiError::Unauthorized)?;
    if !key.allowed_ips.is_empty() && !ip.is_some_and(|ip| key.allowed_ips.iter().any(|a| a.parse::<IpAddr>().is_ok_and(|x| x == ip))) {
        return Err(ApiError::Denied("Dieser API-Schlüssel ist für deine IP nicht freigegeben".into()));
    }
    if forbidden_for_keys(path) || forbidden_method_for_keys(method, path) {
        return Err(ApiError::Denied("Mit API-Schlüsseln nicht erlaubt".into()));
    }
    if key.read_only && !matches!(*method, Method::GET | Method::HEAD) {
        return Err(ApiError::Denied("Dieser API-Schlüssel darf nur lesen".into()));
    }
    {
        let mut rl = s.api_rate.lock().unwrap();
        let e = rl.entry(key.id).or_insert((0, Instant::now()));
        if e.1.elapsed().as_secs() >= 60 {
            *e = (0, Instant::now());
        }
        e.0 += 1;
        if e.0 > RATE_PER_MINUTE {
            return Err(ApiError::TooManyRequests);
        }
    }
    if key.last_used_at.is_none_or(|t| Utc::now() - t > chrono::Duration::minutes(1)) {
        let _ = sqlx::query("UPDATE api_keys SET last_used_at = now() WHERE id = $1").bind(key.id).execute(&s.db).await;
    }
    // Handelt im Namen des Admins, der den Schlüssel erstellt hat (für das Audit-Log).
    let actor = key.created_by.ok_or(ApiError::Unauthorized)?;
    Ok(CurrentUser { id: actor, tenant_id: s.tenant_id, username: format!("api:{}", key.name), email: String::new(), is_admin: true })
}

// ---------------- Verwaltung der Schlüssel (nur in der Weboberfläche) ----------------

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/api-keys", get(list).post(create))
        .route("/api/admin/api-keys/{id}", delete(remove))
        .route("/api/admin/settings", get(get_settings).put(put_settings))
}

async fn list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<KeyListRow> = sqlx::query_as(
        "SELECT id, name, prefix, read_only, allowed_ips, last_used_at, created_at FROM api_keys WHERE tenant_id = $1 ORDER BY created_at DESC",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!({
        "features": { "api": true, "headless": true },
        "keys": rows.into_iter().map(|(id, name, prefix, ro, ips, last, created)| json!({
            "id": id, "name": name, "prefix": prefix, "read_only": ro, "allowed_ips": ips, "last_used_at": last, "created_at": created
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct CreateKey {
    name: String,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    allowed_ips: Vec<String>,
}

async fn create(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<CreateKey>) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(bad("Name: 1–64 Zeichen"));
    }
    let ips: Vec<String> = req.allowed_ips.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).map(str::to_string).collect();
    for ip in &ips {
        ip.parse::<IpAddr>().map_err(|_| bad(format!("ungültige IP: {ip}")))?;
    }
    let key = format!("{KEY_PREFIX}{}", random_token(30));
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO api_keys (id, tenant_id, name, prefix, key_hash, read_only, allowed_ips, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(name)
        .bind(&key[..12])
        .bind(sha256_hex(&key))
        .bind(req.read_only)
        .bind(&ips)
        .bind(admin.id)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "api_key.create", json!({ "key": id, "name": name })).await;
    // Der Schlüssel wird nur dieses eine Mal angezeigt.
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "key": key }))))
}

async fn remove(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM api_keys WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "api_key.delete", json!({ "key": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Einstellungen (Headless: Kunden-Login abschalten) ----------------

/// Dürfen sich Kunden (Nicht-Admins) im Panel anmelden? (abschaltbar, wenn Kunden nur über die eigene Webseite arbeiten)
pub async fn customer_login_allowed(s: &AppState) -> bool {
    // Im Speicher gehalten (wird bei jeder Kunden-Anfrage geprüft); geändert nur über die Einstellungen.
    s.customer_login.load(std::sync::atomic::Ordering::Relaxed)
}

pub async fn load_customer_login(s: &AppState) {
    let row: Option<(bool,)> = sqlx::query_as("SELECT customer_login FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
    s.customer_login.store(row.is_none_or(|(b,)| b), std::sync::atomic::Ordering::Relaxed);
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> Json<Value> {
    let origins = s.embed_origins.read().unwrap().clone();
    Json(json!({ "customer_login": customer_login_allowed(&s).await, "headless_available": true, "embed_origins": origins }))
}

#[derive(Deserialize)]
struct Settings {
    customer_login: Option<bool>,
    /// Webseiten, auf denen Bausteine eingebettet werden dürfen.
    embed_origins: Option<Vec<String>>,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<Settings>) -> ApiResult<Json<Value>> {
    let origins = match &req.embed_origins {
        Some(list) => {
            if list.len() > 20 {
                return Err(bad("maximal 20 Webseiten"));
            }
            let mut out = Vec::new();
            for o in list.iter().filter(|o| !o.trim().is_empty()) {
                out.push(crate::embed::normalize_origin(o).ok_or_else(|| bad(format!("„{o}“ ist keine gültige Webseiten-Adresse (z. B. https://www.firma.de)")))?);
            }
            out.sort();
            out.dedup();
            Some(out)
        }
        None => None,
    };
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, customer_login, embed_origins) VALUES ($1, COALESCE($2, true), COALESCE($3, '{}'))
         ON CONFLICT (tenant_id) DO UPDATE SET customer_login = COALESCE($2, panel_settings.customer_login), embed_origins = COALESCE($3, panel_settings.embed_origins)",
    )
    .bind(s.tenant_id)
    .bind(req.customer_login)
    .bind(&origins)
    .execute(&s.db)
    .await?;
    if req.customer_login == Some(false) {
        // Bestehende Kunden-Sitzungen sofort beenden.
        sqlx::query("DELETE FROM sessions WHERE user_id IN (SELECT id FROM users WHERE tenant_id = $1 AND NOT is_admin)").bind(s.tenant_id).execute(&s.db).await?;
    }
    crate::embed::load_origins(&s).await;
    load_customer_login(&s).await;
    s.audit(Some(admin.id), None, "settings.update", json!({ "customer_login": req.customer_login, "embed_origins": origins })).await;
    Ok(get_settings(AdminUser(admin), State(s)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_rules() {
        assert!(forbidden_for_keys("/api/admin/api-keys"));
        assert!(forbidden_for_keys("/api/auth/login"));
        assert!(forbidden_for_keys("/api/admin/settings"));
        assert!(forbidden_for_keys("/api/admin/branding"));
        assert!(!forbidden_for_keys("/api/admin/servers"));
        assert!(forbidden_for_keys("/api/admin/webhooks"));
        assert!(forbidden_for_keys("/api/admin/webhooks/abc/test"));
        assert!(forbidden_for_keys("/api/admin/nodes/join-token"));
        assert!(forbidden_method_for_keys(&Method::POST, "/api/admin/nodes"));
        assert!(!forbidden_method_for_keys(&Method::GET, "/api/admin/nodes"));
        assert!(forbidden_method_for_keys(&Method::PUT, "/api/admin/templates/abc"));
        assert!(forbidden_method_for_keys(&Method::POST, "/api/admin/gem-catalog/rust/import"));
        assert!(!forbidden_method_for_keys(&Method::GET, "/api/admin/templates"));
        assert!(forbidden_method_for_keys(&Method::GET, "/api/admin/nodes/abc/database"));
        // Umzug in eine CPU-Klasse ist für Schlüssel erlaubt (node_id lehnt transfer.rs ab).
        assert!(!forbidden_method_for_keys(&Method::POST, "/api/admin/servers/abc/transfer"));
        assert!(!forbidden_method_for_keys(&Method::GET, "/api/admin/servers/abc/transfer"));
        // Import von Pterodactyl/Pelican bleibt gesperrt.
        assert!(forbidden_for_keys("/api/admin/migrate/pterodactyl/start"));
        assert!(!forbidden_for_keys("/api/admin/nodes"));
    }
}
