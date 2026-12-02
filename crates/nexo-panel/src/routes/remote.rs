//! Endpunkte, die nur Nodes aufrufen (Authentifizierung mit dem Node-Token).

use crate::{
    auth::{clear_limits, is_limited, record_failure, verify_password, ARGON_SLOTS},
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/remote/sftp-auth", post(sftp_auth))
}

/// Prüft, dass die Anfrage wirklich von diesem Node kommt (Token im Header, konstante Laufzeit).
pub(crate) async fn authenticate_node(s: &AppState, headers: &HeaderMap) -> ApiResult<Uuid> {
    let node_id: Uuid = headers.get("x-node-id").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or(ApiError::Unauthorized)?;
    let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).ok_or(ApiError::Unauthorized)?;
    let row: Option<(String,)> = sqlx::query_as("SELECT token_enc FROM nodes WHERE id = $1 AND tenant_id = $2").bind(node_id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let expected = s.secrets.decrypt(&row.ok_or(ApiError::Unauthorized)?.0)?;
    if !bool::from(given.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(ApiError::Unauthorized);
    }
    Ok(node_id)
}

#[derive(Deserialize)]
struct SftpAuth {
    username: String,
    password: String,
    #[serde(default)]
    ip: String,
}

/// SFTP-Benutzername: `<panel-benutzer>.<erste 8 Zeichen der Server-ID>`.
pub fn sftp_username(user: &str, server_id: Uuid) -> String {
    format!("{user}.{}", &server_id.simple().to_string()[..8])
}

async fn sftp_auth(State(s): State<AppState>, headers: HeaderMap, Json(req): Json<SftpAuth>) -> ApiResult<Json<Value>> {
    let node_id = authenticate_node(&s, &headers).await?;
    // Demo: kein SFTP (sonst ließen sich Dateien ändern).
    if crate::demo::enabled(&s) {
        return Err(ApiError::BadRequest("Anmeldung abgelehnt".into()));
    }
    let ip = req.ip.parse::<std::net::IpAddr>().map(|i| i.to_string()).unwrap_or_else(|_| "unbekannt".into());
    let denied = || ApiError::BadRequest("Anmeldung abgelehnt".into());
    if req.username.len() > 300 || req.password.len() > 1024 {
        return Err(denied());
    }
    let (login, short) = req.username.rsplit_once('.').ok_or_else(denied)?;
    // Sperren pro IP, pro Benutzer (ohne Server-Kürzel – sonst ließe sich pro Server neu raten)
    // und pro Node; gezählt werden nur Fehlversuche.
    let ip_key = format!("sftp-ip:{ip}");
    let user_key = format!("sftp-user:{}", login.to_lowercase());
    let node_key = format!("sftp-node:{node_id}");
    is_limited(&s, &ip_key, 10)?;
    is_limited(&s, &user_key, 30)?;
    is_limited(&s, &node_key, 500)?;
    let fail = |s: &AppState| {
        record_failure(s, &[&ip_key, &user_key, &node_key]);
        denied()
    };
    if short.len() != 8 || !short.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(denied());
    }

    let user: Option<(Uuid, String, bool, bool)> =
        sqlx::query_as("SELECT id, password_hash, is_admin, disabled FROM users WHERE tenant_id = $1 AND lower(username) = lower($2)")
            .bind(s.tenant_id)
            .bind(login)
            .fetch_optional(&s.db)
            .await?;
    let Some((user_id, user_hash, is_admin, disabled)) = user else {
        // Unbekannter Benutzer: trotzdem Argon2 rechnen (gleiche Antwortzeit).
        let pw = req.password.clone();
        let _slot = ARGON_SLOTS.acquire().await.map_err(|e| anyhow::anyhow!(e))?;
        let _ = tokio::task::spawn_blocking(move || crate::auth::hash_password(&pw)).await;
        return Err(fail(&s));
    };
    if disabled {
        return Err(fail(&s));
    }
    // Server muss auf genau DIESEM Node liegen und dem Benutzer gehören (oder Admin).
    // Unterbenutzer mit Datei-Recht dürfen auch – aber nur mit ihrem eigenen Panel-Passwort.
    let candidates: Vec<(Uuid, Uuid, bool, Option<String>, bool)> = sqlx::query_as(
        "SELECT v.id, v.owner_id, v.suspended, v.sftp_password_hash,
                EXISTS (SELECT 1 FROM server_users su WHERE su.server_id = v.id AND su.user_id = $4 AND 'files' = ANY(su.permissions))
         FROM servers v
         WHERE v.tenant_id = $1 AND v.node_id = $2 AND left(replace(v.id::text, '-', ''), 8) = lower($3)",
    )
    .bind(s.tenant_id)
    .bind(node_id)
    .bind(short)
    .bind(user_id)
    .fetch_all(&s.db)
    .await?;
    let allowed: Vec<(Uuid, Option<String>)> = candidates
        .into_iter()
        .filter(|(_, owner, suspended, _, sub)| (*owner == user_id || is_admin || *sub) && !suspended)
        .map(|(id, owner, _, h, _)| (id, if owner == user_id || is_admin { h } else { None }))
        .collect();
    let [(server_id, server_hash)] = allowed.as_slice() else { return Err(fail(&s)) };
    let server_id = *server_id;
    // Gültig: das eigene SFTP-Passwort dieses Servers – oder (nur Kunden) das Panel-Passwort.
    // Administratoren melden sich nie mit ihrem Panel-Passwort per SFTP an: ein übernommener
    // Node könnte es sonst mitlesen und damit das ganze Panel übernehmen.
    let (pw, uh, sh) = (req.password.clone(), user_hash, server_hash.clone());
    let _slot = ARGON_SLOTS.acquire().await.map_err(|e| anyhow::anyhow!(e))?;
    let valid = tokio::task::spawn_blocking(move || sh.is_some_and(|h| verify_password(&pw, &h)) || (!is_admin && verify_password(&pw, &uh))).await.unwrap_or(false);
    drop(_slot);
    if !valid {
        return Err(fail(&s));
    }
    clear_limits(&s, &[&ip_key, &user_key]);
    s.audit(Some(user_id), Some(server_id), "sftp.login", json!({ "ip": ip })).await;
    Ok(Json(json!({ "server_id": server_id, "username": req.username })))
}
