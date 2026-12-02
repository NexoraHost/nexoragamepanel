//! Datenschutz (DSGVO): Auskunft/Export (Art. 15/20), Löschung (Art. 17), aktive Sitzungen,
//! Aufbewahrungsfristen (Art. 5 – Speicherbegrenzung, Datensparsamkeit).

use crate::{
    account::{check_second_factor, no_api, require_password},
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/account/sessions", get(sessions).delete(end_others))
        .route("/api/account/sessions/{id}", delete(end_session))
        .route("/api/account/export", get(export))
        .route("/api/account/delete", axum::routing::post(delete_self))
        .route("/api/admin/privacy", get(get_settings).put(put_settings))
}

// ---------------- Sitzungen ----------------

async fn sessions(user: CurrentUser, State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    let current = crate::auth::session_id(&headers).unwrap_or_default();
    type Row = (String, Option<String>, Option<String>, DateTime<Utc>, DateTime<Utc>);
    let rows: Vec<Row> = sqlx::query_as("SELECT id, ip, user_agent, created_at, last_seen_at FROM sessions WHERE user_id = $1 AND expires_at > now() ORDER BY last_seen_at DESC")
        .bind(user.id)
        .fetch_all(&s.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, ip, ua, created, seen)| json!({
            // Kürzel des Hashes genügt zur Auswahl – der eigentliche Sitzungs-Token verlässt nie den Cookie.
            "id": id.chars().take(16).collect::<String>(), "current": id == current,
            "ip": ip, "user_agent": ua, "created_at": created, "last_seen_at": seen,
        }))
        .collect::<Vec<_>>())))
}

async fn end_session(user: CurrentUser, State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    no_api(&user)?;
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::NotFound);
    }
    let r = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND left(id, 16) = $2").bind(user.id).bind(&id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(user.id), None, "account.session_end", json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn end_others(user: CurrentUser, State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    let current = crate::auth::session_id(&headers).unwrap_or_default();
    let r = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id <> $2").bind(user.id).bind(current).execute(&s.db).await?;
    s.audit(Some(user.id), None, "account.sessions_end", json!({ "count": r.rows_affected() })).await;
    Ok(Json(json!({ "ended": r.rows_affected() })))
}

// ---------------- Auskunft / Export ----------------

/// Alle gespeicherten Daten zur eigenen Person als JSON-Datei (maschinenlesbar, Art. 15 und 20).
async fn export(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Response> {
    no_api(&user)?;
    let id = user.id;
    let q = |sql: &'static str| sqlx::query_scalar::<_, Option<Value>>(sql).bind(id);
    let account = q("SELECT json_build_object('id', id, 'username', username, 'email', email, 'is_admin', is_admin, 'created_at', created_at,
                     'last_login_at', last_login_at, 'external_id', external_id, 'two_factor', totp_enabled, 'disabled', disabled) FROM users WHERE id = $1")
        .fetch_one(&s.db)
        .await?;
    let sessions = q("SELECT json_agg(json_build_object('created_at', created_at, 'last_seen_at', last_seen_at, 'expires_at', expires_at, 'ip', ip, 'user_agent', user_agent) ORDER BY created_at)
                      FROM sessions WHERE user_id = $1")
        .fetch_one(&s.db)
        .await?;
    let servers = q("SELECT json_agg(json_build_object('id', v.id, 'name', v.name, 'description', v.description, 'created_at', v.created_at, 'external_id', v.external_id,
                        'game', t.name, 'node', n.name, 'memory_mb', v.memory_mb, 'cpu_percent', v.cpu_percent, 'disk_mb', v.disk_mb,
                        'addresses', (SELECT json_agg(a.ip || ':' || a.port) FROM allocations a WHERE a.server_id = v.id),
                        'backups', (SELECT json_agg(json_build_object('name', b.name, 'created_at', b.created_at, 'size_bytes', b.size_bytes, 'state', b.state)) FROM backups b WHERE b.server_id = v.id),
                        'databases', (SELECT json_agg(json_build_object('name', d.db_name, 'username', d.username)) FROM server_databases d WHERE d.server_id = v.id)) ORDER BY v.created_at)
                     FROM servers v LEFT JOIN templates t ON t.id = v.template_id LEFT JOIN nodes n ON n.id = v.node_id WHERE v.owner_id = $1")
        .fetch_one(&s.db)
        .await?;
    let shared = q("SELECT json_agg(json_build_object('server', v.name, 'permissions', su.permissions, 'since', su.created_at))
                    FROM server_users su JOIN servers v ON v.id = su.server_id WHERE su.user_id = $1")
        .fetch_one(&s.db)
        .await?;
    let activity = q("SELECT json_agg(json_build_object('at', created_at, 'action', action, 'server_id', server_id, 'details', details) ORDER BY created_at)
                      FROM audit_log WHERE user_id = $1")
        .fetch_one(&s.db)
        .await?;
    let notifications = q("SELECT json_build_object('email', email, 'discord_webhook_set', discord_url_enc IS NOT NULL, 'events', events, 'muted_servers', muted_servers)
                           FROM notification_settings WHERE user_id = $1")
        .fetch_optional(&s.db)
        .await?
        .flatten();
    let body = json!({
        "export": { "created_at": Utc::now(), "panel": crate::mail::brand(&s), "note": "Alle zu deinem Konto gespeicherten Daten. Dateien deiner Server lädst du per SFTP oder als Backup herunter." },
        "account": account, "sessions": sessions, "servers": servers, "shared_servers": shared,
        "notifications": notifications, "activity": activity,
    });
    s.audit(Some(user.id), None, "account.export", json!({})).await;
    let name = format!("meine-daten-{}.json", Utc::now().format("%Y-%m-%d"));
    Ok((
        [(header::CONTENT_TYPE, "application/json".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))],
        serde_json::to_vec_pretty(&body).map_err(anyhow::Error::from)?,
    )
        .into_response())
}

// ---------------- Löschung ----------------

/// Personenbezug aus Protokollen entfernen, bevor ein Konto gelöscht wird.
/// Die Zeilen selbst bleiben (Nachvollziehbarkeit am Server), aber ohne IP, Namen oder E-Mail.
pub async fn forget_user(s: &AppState, id: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE audit_log SET ip = NULL, details = details - 'ip' - 'username' - 'email' - 'user_agent' WHERE user_id = $1").bind(id).execute(&s.db).await?;
    // Einträge anderer über diese Person (z. B. „Benutzer angelegt: max“) – nur die ID bleibt, ohne Bezug.
    sqlx::query("UPDATE audit_log SET details = details - 'username' - 'email' - 'name' WHERE details->>'user' = $1 OR details->>'user_id' = $1")
        .bind(id.to_string())
        .execute(&s.db)
        .await?;
    sqlx::query("DELETE FROM migration_items WHERE kind = 'user' AND local_id = $1").bind(id).execute(&s.db).await?;
    Ok(())
}

#[derive(Deserialize)]
struct DeleteReq {
    password: String,
    #[serde(default)]
    code: String,
}

/// Eigenes Konto löschen – nur ohne eigene Server (die hängen am Vertrag mit dem Anbieter).
async fn delete_self(user: CurrentUser, State(s): State<AppState>, Json(r): Json<DeleteReq>) -> ApiResult<Response> {
    no_api(&user)?;
    if user.is_admin {
        return Err(ApiError::Denied("Administratoren werden von einem anderen Administrator gelöscht".into()));
    }
    require_password(&s, &user, &r.password).await?;
    let (two_factor,): (bool,) = sqlx::query_as("SELECT totp_enabled FROM users WHERE id = $1").bind(user.id).fetch_one(&s.db).await?;
    if two_factor && !check_second_factor(&s, user.id, &r.code).await? {
        return Err(bad("Code stimmt nicht"));
    }
    let (servers,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers WHERE owner_id = $1").bind(user.id).fetch_one(&s.db).await?;
    if servers > 0 {
        return Err(ApiError::Conflict("Zu deinem Konto gehören noch Server – bitte wende dich zum Löschen an deinen Anbieter".into()));
    }
    crate::routes::trash::purge_owned(&s, user.id).await?;
    forget_user(&s, user.id).await?;
    sqlx::query("DELETE FROM users WHERE id = $1").bind(user.id).execute(&s.db).await?;
    s.audit(None, None, "user.self_delete", json!({ "user": user.id })).await;
    crate::webhooks::emit(&s, "user.deleted", json!({ "user_id": user.id, "self": true })).await;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, format!("{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0", crate::auth::COOKIE))]).into_response())
}

// ---------------- Aufbewahrungsfristen ----------------

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let (audit_days, ip_days) = retention(&s).await;
    Ok(Json(json!({ "audit_days": audit_days, "ip_days": ip_days })))
}

#[derive(Deserialize)]
struct SettingsReq {
    audit_days: i32,
    ip_days: i32,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    if !(30..=730).contains(&r.audit_days) || !(1..=180).contains(&r.ip_days) || r.ip_days > r.audit_days {
        return Err(bad("Aktivität 30–730 Tage, IP-Adressen 1–180 Tage (höchstens so lange wie die Aktivität)"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, audit_days, ip_days) VALUES ($1, $2, $3) ON CONFLICT (tenant_id) DO UPDATE SET audit_days = $2, ip_days = $3",
    )
    .bind(s.tenant_id)
    .bind(r.audit_days)
    .bind(r.ip_days)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "settings.privacy", json!({ "audit_days": r.audit_days, "ip_days": r.ip_days })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn retention(s: &AppState) -> (i32, i32) {
    sqlx::query_as("SELECT audit_days, ip_days FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten().unwrap_or((180, 30))
}

/// Stündlich: altes Protokoll löschen, IP-Adressen früher entfernen.
pub async fn worker(s: AppState) {
    loop {
        let (audit_days, ip_days) = retention(&s).await;
        let _ = sqlx::query("DELETE FROM audit_log WHERE tenant_id = $1 AND created_at < now() - make_interval(days => $2)").bind(s.tenant_id).bind(audit_days).execute(&s.db).await;
        let _ = sqlx::query(
            "UPDATE audit_log SET ip = NULL, details = details - 'ip' - 'user_agent'
             WHERE tenant_id = $1 AND created_at < now() - make_interval(days => $2) AND (ip IS NOT NULL OR details ? 'ip' OR details ? 'user_agent')",
        )
        .bind(s.tenant_id)
        .bind(ip_days)
        .execute(&s.db)
        .await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
