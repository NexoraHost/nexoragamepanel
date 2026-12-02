//! Login-Link ohne Passwort („Zum Panel“-Button auf der Webseite des Betreibers).
//! Die Webseite fordert per API einen Link an (einmalig, 60 s gültig) und leitet den Kunden
//! dorthin weiter – er ist dann im Panel angemeldet.

use crate::{
    apikey::customer_login_allowed,
    auth::{client_ip, create_session, AdminUser, CUSTOMER_LOGIN_OFF},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use uuid::Uuid;

const VALID_SECS: i64 = 60;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users/{id}/login-link", post(create_link))
        .route("/api/auth/sso/{token}", get(consume))
}

#[derive(Deserialize, Default)]
struct LinkReq {
    /// Ziel im Panel nach dem Login, z. B. `/server/<id>` (nur relative Pfade).
    #[serde(default)]
    redirect_to: Option<String>,
}

/// Nur interne, relative Ziele (kein offener Redirect auf fremde Seiten).
fn safe_redirect(to: Option<&str>) -> ApiResult<String> {
    let to = to.unwrap_or("/").trim();
    // Steuerzeichen (z. B. Tab) entfernen Browser – aus "/\t/x" würde sonst "//x" (fremde Seite).
    if !to.starts_with('/') || to.starts_with("//") || to.contains('\\') || to.chars().any(char::is_control) || to.len() > 200 {
        return Err(bad("redirect_to muss ein Pfad im Panel sein, z. B. /server/<id>"));
    }
    Ok(to.to_string())
}

async fn create_link(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(user_id): Path<Uuid>, body: Option<Json<LinkReq>>) -> ApiResult<Json<Value>> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let redirect = safe_redirect(req.redirect_to.as_deref())?;
    let row: Option<(bool, bool)> = sqlx::query_as("SELECT is_admin, disabled FROM users WHERE id = $1 AND tenant_id = $2").bind(user_id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (is_admin, disabled) = row.ok_or(ApiError::NotFound)?;
    if disabled {
        return Err(bad("Benutzer ist gesperrt"));
    }
    // Login-Links umgehen Passwort und Zwei-Faktor-Anmeldung – für Administratoren daher nie.
    if is_admin {
        return Err(ApiError::Denied("Login-Links gibt es nur für Kunden, nicht für Administratoren".into()));
    }
    if !is_admin && !customer_login_allowed(&s).await {
        return Err(ApiError::Denied("Kunden-Login ist abgeschaltet (Headless) – Login-Links sind deaktiviert".into()));
    }
    let token = random_token(32);
    sqlx::query("INSERT INTO sso_tokens (token_hash, user_id, redirect_to, expires_at) VALUES ($1, $2, $3, now() + make_interval(secs => $4))")
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(&redirect)
        .bind(VALID_SECS as f64)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "sso.link", json!({ "user": user_id })).await;
    Ok(Json(json!({ "url": format!("{}/api/auth/sso/{token}", s.public_url()), "expires_in": VALID_SECS })))
}

async fn consume(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(token): Path<String>) -> ApiResult<Response> {
    // Atomar einlösen: jeder Link funktioniert genau einmal.
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE sso_tokens SET used_at = now() WHERE token_hash = $1 AND used_at IS NULL AND expires_at > now() RETURNING user_id, redirect_to",
    )
    .bind(sha256_hex(&token))
    .fetch_optional(&s.db)
    .await?;
    let Some((user_id, redirect)) = row else {
        return Ok((StatusCode::GONE, axum::response::Html("<h1>Link abgelaufen</h1><p>Bitte auf der Webseite erneut auf „Zum Panel“ klicken.</p>")).into_response());
    };
    let (is_admin, disabled): (bool, bool) = sqlx::query_as("SELECT is_admin, disabled FROM users WHERE id = $1").bind(user_id).fetch_one(&s.db).await?;
    if disabled || (!is_admin && !customer_login_allowed(&s).await) {
        return Err(ApiError::Denied(CUSTOMER_LOGIN_OFF.into()));
    }
    let ip = client_ip(&addr, &headers);
    let (_, cookie) = create_session(&s, user_id, &ip, &headers).await?;
    s.audit(Some(user_id), None, "auth.sso", json!({ "ip": ip })).await;
    let mut resp = (StatusCode::SEE_OTHER, [(header::LOCATION, HeaderValue::from_str(&redirect).map_err(anyhow::Error::from)?)]).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(anyhow::Error::from)?);
    resp.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_inside_panel() {
        assert_eq!(safe_redirect(None).unwrap(), "/");
        assert_eq!(safe_redirect(Some("/server/abc")).unwrap(), "/server/abc");
        assert!(safe_redirect(Some("https://boese.example")).is_err());
        assert!(safe_redirect(Some("//boese.example")).is_err());
        assert!(safe_redirect(Some("/\\boese.example")).is_err());
        assert!(safe_redirect(Some("/x\r\nSet-Cookie: a=b")).is_err());
    }
}
