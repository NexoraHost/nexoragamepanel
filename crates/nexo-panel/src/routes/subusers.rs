//! Unterbenutzer: Der Besitzer lädt per Link ein und vergibt Rechte.
//!
//! Bewusst per Einladungslink statt „Benutzer per E-Mail suchen“: So kann niemand herausfinden,
//! welche E-Mail-Adressen im Panel ein Konto haben. Wer noch kein Konto hat, legt über den Link eines an.

use crate::{
    auth::{client_ip, create_session, hash_password, is_limited, record_failure, validate_password, CurrentUser},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    routes::servers::{access, load, PERMISSIONS},
    state::AppState,
};
use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use uuid::Uuid;

/// Unterbenutzer + offene Einladungen pro Server.
const MAX_SUBUSERS: i64 = 20;
const INVITE_DAYS: i32 = 7;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/users", get(list))
        .route("/api/servers/{id}/users/{uid}", put(update).delete(remove))
        .route("/api/servers/{id}/invites", post(invite))
        .route("/api/servers/{id}/invites/{iid}", delete(revoke))
        .route("/api/invites/{token}", get(show))
        .route("/api/invites/{token}/accept", post(accept))
        .route("/api/invites/{token}/register", post(register))
}

fn clean_perms(perms: &[String]) -> ApiResult<Vec<String>> {
    if perms.is_empty() {
        return Err(bad("Mindestens ein Recht auswählen"));
    }
    let mut out: Vec<String> = Vec::new();
    for p in perms {
        if !PERMISSIONS.contains(&p.as_str()) {
            return Err(bad(format!("Unbekanntes Recht „{p}“")));
        }
        if !out.contains(p) {
            out.push(p.clone());
        }
    }
    Ok(out)
}

async fn list(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    load(&s, &user, id).await?;
    type SubRow = (Uuid, String, Vec<String>, DateTime<Utc>, Option<DateTime<Utc>>);
    let users: Vec<SubRow> = sqlx::query_as(
        "SELECT u.id, u.username, su.permissions, su.created_at, u.last_login_at FROM server_users su JOIN users u ON u.id = su.user_id
         WHERE su.server_id = $1 ORDER BY su.created_at",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    type InvRow = (String, Vec<String>, String, DateTime<Utc>, DateTime<Utc>);
    let invites: Vec<InvRow> =
        sqlx::query_as("SELECT id, permissions, note, expires_at, created_at FROM server_invites WHERE server_id = $1 AND expires_at > now() ORDER BY created_at")
            .bind(id)
            .fetch_all(&s.db)
            .await?;
    Ok(Json(json!({
        "permissions": PERMISSIONS,
        "max": MAX_SUBUSERS,
        "users": users.into_iter().map(|(id, username, permissions, created_at, last_login)| json!({ "id": id, "username": username, "permissions": permissions, "created_at": created_at, "last_login_at": last_login })).collect::<Vec<_>>(),
        // Nur ein Kürzel der ID – der eigentliche Link wird nur beim Anlegen einmal angezeigt.
        "invites": invites.into_iter().map(|(iid, permissions, note, expires_at, created_at)| json!({ "id": iid, "permissions": permissions, "note": note, "expires_at": expires_at, "created_at": created_at })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct InviteReq {
    permissions: Vec<String>,
    #[serde(default)]
    note: String,
    /// Optional: Link direkt per E-Mail schicken.
    #[serde(default)]
    email: Option<String>,
}

async fn invite(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<InviteReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load(&s, &user, id).await?;
    let perms = clean_perms(&req.permissions)?;
    let note: String = req.note.trim().chars().take(100).collect();
    let (count,): (i64,) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM server_users WHERE server_id = $1) + (SELECT count(*) FROM server_invites WHERE server_id = $1 AND expires_at > now())",
    )
    .bind(id)
    .fetch_one(&s.db)
    .await?;
    if count >= MAX_SUBUSERS {
        return Err(ApiError::Conflict(format!("Höchstens {MAX_SUBUSERS} Unterbenutzer und offene Einladungen pro Server")));
    }
    let token = random_token(32);
    let iid = sha256_hex(&token);
    let (expires_at,): (DateTime<Utc>,) = sqlx::query_as(
        "INSERT INTO server_invites (id, server_id, created_by, permissions, note, expires_at) VALUES ($1, $2, $3, $4, $5, now() + make_interval(days => $6)) RETURNING expires_at",
    )
    .bind(&iid)
    .bind(row.id)
    .bind(user.id)
    .bind(&perms)
    .bind(&note)
    .bind(INVITE_DAYS)
    .fetch_one(&s.db)
    .await?;
    let url = format!("{}/einladung/{token}", s.public_url());
    let mut mailed = false;
    if let Some(to) = req.email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        if to.parse::<lettre::Address>().is_err() {
            return Err(bad("E-Mail-Adresse ungültig"));
        }
        if crate::mail::config(&s).await.is_some() {
            let brand = crate::mail::brand(&s);
            crate::mail::send_later(
                &s,
                to.to_string(),
                format!("Einladung zu „{}“ – {brand}", row.name),
                format!("Hallo,\n\n{} lädt dich zum Server „{}“ ein. Über diesen Link nimmst du die Einladung an (7 Tage gültig):\n\n{url}\n\nNoch kein Konto? Das legst du über den Link an.\n", user.username, row.name),
            );
            mailed = true;
        }
    }
    s.audit(Some(user.id), Some(id), "subuser.invite", json!({ "permissions": perms, "mailed": mailed })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": iid, "url": url, "expires_at": expires_at, "mailed": mailed }))))
}

async fn revoke(user: CurrentUser, State(s): State<AppState>, Path((id, iid)): Path<(Uuid, String)>) -> ApiResult<StatusCode> {
    load(&s, &user, id).await?;
    let r = sqlx::query("DELETE FROM server_invites WHERE id = $1 AND server_id = $2").bind(&iid).bind(id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PermReq {
    permissions: Vec<String>,
}

async fn update(user: CurrentUser, State(s): State<AppState>, Path((id, uid)): Path<(Uuid, Uuid)>, Json(req): Json<PermReq>) -> ApiResult<StatusCode> {
    load(&s, &user, id).await?;
    let perms = clean_perms(&req.permissions)?;
    let r = sqlx::query("UPDATE server_users SET permissions = $3 WHERE server_id = $1 AND user_id = $2").bind(id).bind(uid).bind(&perms).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(user.id), Some(id), "subuser.update", json!({ "user": uid, "permissions": perms })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Besitzer entfernt einen Unterbenutzer – oder ein Unterbenutzer verlässt den Server selbst.
async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, uid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let acc = access(&s, &user, id).await?;
    if !acc.full && uid != user.id {
        return Err(ApiError::Denied("Das darf nur der Besitzer des Servers".into()));
    }
    let r = sqlx::query("DELETE FROM server_users WHERE server_id = $1 AND user_id = $2").bind(id).bind(uid).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(user.id), Some(id), "subuser.remove", json!({ "user": uid })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Gültige Einladung: (Server, Servername, Spiel, Einladender, Rechte, Ablauf, Besitzer).
type InviteRow = (Uuid, String, Option<String>, String, Vec<String>, DateTime<Utc>, Uuid);

async fn find_invite(s: &AppState, token: &str) -> ApiResult<InviteRow> {
    if token.len() > 100 {
        return Err(ApiError::NotFound);
    }
    let row: Option<InviteRow> = sqlx::query_as(
        "SELECT v.id, v.name, t.name, u.username, i.permissions, i.expires_at, v.owner_id
         FROM server_invites i JOIN servers v ON v.id = i.server_id JOIN users u ON u.id = i.created_by LEFT JOIN templates t ON t.id = v.template_id
         WHERE i.id = $1 AND v.tenant_id = $2 AND i.expires_at > now()",
    )
    .bind(sha256_hex(token))
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    row.ok_or_else(|| ApiError::BadRequest("Diese Einladung ist ungültig oder abgelaufen".into()))
}

/// Öffentlich (mit dem geheimen Link): Was wird angeboten?
async fn show(State(s): State<AppState>, headers: HeaderMap, Path(token): Path<String>) -> ApiResult<Json<Value>> {
    let (_, name, game, inviter, perms, expires_at, _) = find_invite(&s, &token).await?;
    let me = crate::auth::user_from_headers(&s, &headers).await.ok();
    Ok(Json(json!({
        "server": name, "game": game, "invited_by": inviter, "permissions": perms, "expires_at": expires_at,
        "logged_in_as": me.map(|u| u.username),
        "registration": crate::apikey::customer_login_allowed(&s).await,
    })))
}

async fn join(s: &AppState, token: &str, user_id: Uuid) -> ApiResult<Uuid> {
    let (server_id, _, _, _, perms, _, owner) = find_invite(s, token).await?;
    if owner == user_id {
        return Err(bad("Das ist dein eigener Server"));
    }
    let mut tx = s.db.begin().await?;
    // Einladung nur einmal nutzbar (gleichzeitige Annahmen: nur eine gewinnt).
    let r = sqlx::query("DELETE FROM server_invites WHERE id = $1").bind(sha256_hex(token)).execute(&mut *tx).await?;
    if r.rows_affected() == 0 {
        return Err(bad("Diese Einladung wurde schon benutzt"));
    }
    sqlx::query("INSERT INTO server_users (server_id, user_id, permissions) VALUES ($1, $2, $3) ON CONFLICT (server_id, user_id) DO UPDATE SET permissions = EXCLUDED.permissions")
        .bind(server_id)
        .bind(user_id)
        .bind(&perms)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    s.audit(Some(user_id), Some(server_id), "subuser.join", json!({ "permissions": perms })).await;
    Ok(server_id)
}

async fn accept(user: CurrentUser, State(s): State<AppState>, Path(token): Path<String>) -> ApiResult<Json<Value>> {
    if crate::routes::admin::is_api_key(&user) {
        return Err(ApiError::Forbidden);
    }
    let server_id = join(&s, &token, user.id).await?;
    Ok(Json(json!({ "server_id": server_id })))
}

#[derive(Deserialize)]
struct RegisterReq {
    username: String,
    email: String,
    password: String,
}

/// Neues Kundenkonto über einen Einladungslink (sonst gibt es keine Selbstregistrierung).
async fn register(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(token): Path<String>, Json(req): Json<RegisterReq>) -> ApiResult<Response> {
    if !crate::apikey::customer_login_allowed(&s).await {
        return Err(ApiError::Denied(crate::auth::CUSTOMER_LOGIN_OFF.into()));
    }
    let ip = client_ip(&addr, &headers);
    let key = format!("register:{ip}");
    is_limited(&s, &key, 5)?;
    find_invite(&s, &token).await?;
    let username = req.username.trim().to_string();
    let email = req.email.trim().to_lowercase();
    crate::routes::admin::validate_username(&username)?;
    if !email.contains('@') || email.len() > 254 || email.chars().any(char::is_whitespace) {
        return Err(bad("Bitte eine gültige E-Mail-Adresse angeben"));
    }
    validate_password(&req.password)?;
    let (taken,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM users WHERE tenant_id = $1 AND (lower(username) = lower($2) OR lower(email) = $3))")
        .bind(s.tenant_id)
        .bind(&username)
        .bind(&email)
        .fetch_one(&s.db)
        .await?;
    // Jeder Versuch zählt für die IP-Sperre – auch abgelehnte (sonst ließen sich vergebene Namen/E-Mails abfragen).
    record_failure(&s, &[&key]);
    if taken || username.to_lowercase().starts_with("api:") {
        return Err(bad("Benutzername oder E-Mail ist schon vergeben – dann bitte anmelden und die Einladung annehmen"));
    }
    let pw = req.password.clone();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    let user_id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, tenant_id, email, username, password_hash, is_admin) VALUES ($1, $2, $3, $4, $5, false)")
        .bind(user_id)
        .bind(s.tenant_id)
        .bind(&email)
        .bind(&username)
        .bind(hash)
        .execute(&s.db)
        .await?;
    crate::webhooks::emit(&s, "user.created", json!({ "user_id": user_id, "username": username, "external_id": null, "via": "invite" })).await;
    s.audit(Some(user_id), None, "user.register", json!({ "ip": ip })).await;
    let server_id = join(&s, &token, user_id).await?;
    let (_, cookie) = create_session(&s, user_id, &ip, &headers).await?;
    let mut resp = Json(json!({ "server_id": server_id })).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|e| anyhow::anyhow!(e))?);
    Ok(resp)
}
