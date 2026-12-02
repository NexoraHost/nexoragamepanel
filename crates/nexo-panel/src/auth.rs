//! Anmeldung, Sessions und Zugriffsschutz.
//!
//! - Passwörter: Argon2id.
//! - Session-Token: 256 Bit Zufall im HttpOnly-Cookie; in der DB liegt nur der SHA-256.
//! - CSRF: Cookie mit SameSite=Lax + Pflicht-Header `X-Nexo-Request` bei allen
//!   ändernden Anfragen (fremde Seiten können diesen Header nicht setzen).
//! - Brute-Force: Begrenzung der Login-Versuche pro IP.

use crate::{
    crypto::{random_token, sha256_hex},
    error::{ApiError, ApiResult},
    state::AppState,
};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, time::Instant};
use uuid::Uuid;

pub const COOKIE: &str = "nexo_session";
const MAX_ATTEMPTS: u32 = 10;
const ATTEMPT_WINDOW_SECS: u64 = 300;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CurrentUser {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub username: String,
    pub email: String,
    pub is_admin: bool,
}

/// Nur für Administratoren.
pub struct AdminUser(pub CurrentUser);

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| anyhow::anyhow!("{e}"))?.to_string())
}

pub(crate) fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

pub fn validate_password(password: &str) -> ApiResult<()> {
    if password.chars().count() < 10 {
        return Err(ApiError::BadRequest("Passwort muss mindestens 10 Zeichen haben".into()));
    }
    Ok(())
}

/// ID der aktuellen Sitzung (SHA-256 des Cookies).
pub(crate) fn session_id(headers: &HeaderMap) -> Option<String> {
    session_cookie(headers).map(|t| sha256_hex(&t))
}

fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| {
        let (k, v) = c.trim().split_once('=')?;
        (k == COOKIE).then(|| v.to_string())
    })
}

pub async fn user_from_headers(state: &AppState, headers: &HeaderMap) -> ApiResult<CurrentUser> {
    let token = session_cookie(headers).ok_or(ApiError::Unauthorized)?;
    let sid = sha256_hex(&token);
    let row: Option<(Uuid, Uuid, String, String, bool, bool)> = sqlx::query_as(
        "SELECT u.id, u.tenant_id, u.username, u.email, u.is_admin, s.last_seen_at < now() - interval '5 minutes'
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.id = $1 AND s.expires_at > now() AND NOT u.disabled AND u.tenant_id = $2",
    )
    .bind(&sid)
    .bind(state.tenant_id)
    .fetch_optional(&state.db)
    .await?;
    let (id, tenant_id, username, email, is_admin, stale) = row.ok_or(ApiError::Unauthorized)?;
    // "Zuletzt gesehen" höchstens alle 5 Minuten schreiben – im Hintergrund, ohne die Anfrage aufzuhalten.
    if stale {
        let db = state.db.clone();
        tokio::spawn(async move {
            let _ = sqlx::query("UPDATE sessions SET last_seen_at = now() WHERE id = $1").bind(sid).execute(&db).await;
        });
    }
    Ok(CurrentUser { id, tenant_id, username, email, is_admin })
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        // Einbettungs-Token (Bausteine auf der Webseite): nur ein Server, begrenzte Bereiche.
        if let Some(token) = embed_bearer(&parts.headers) {
            return crate::embed::authenticate(state, &token, parts.uri.path()).await;
        }
        // API-Schlüssel (Webseite/Shop) – gleiche Endpunkte, gleiche Prüfungen.
        if let Some(token) = bearer(&parts.headers) {
            let ip = parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .and_then(|ci| client_ip(&ci.0, &parts.headers).parse().ok());
            return crate::apikey::authenticate(state, &token, &parts.method, parts.uri.path(), ip).await;
        }
        let user = user_from_headers(state, &parts.headers).await?;
        // Pflicht-2FA für Admins gilt überall (sonst käme man mit Passwort allein an jeden Kundenserver).
        // Erreichbar bleiben nur Anmeldung und „Mein Konto“, um 2FA einzurichten.
        let path = parts.uri.path();
        if user.is_admin && !path.starts_with("/api/account") && !path.starts_with("/api/auth/") && crate::account::admin_needs_2fa(state, &user).await {
            return Err(ApiError::Denied(ADMIN_2FA_REQUIRED.into()));
        }
        // Abgeschalteter Kunden-Login: Kunden-Sitzungen gelten nicht.
        if !user.is_admin && !crate::apikey::customer_login_allowed(state).await {
            return Err(ApiError::Denied(CUSTOMER_LOGIN_OFF.into()));
        }
        Ok(user)
    }
}

const ADMIN_2FA_REQUIRED: &str = "Zwei-Faktor-Anmeldung ist für Administratoren Pflicht – bitte unter „Mein Konto“ einrichten";

pub const CUSTOMER_LOGIN_OFF: &str = "Die Verwaltung deiner Server erfolgt über die Webseite deines Anbieters.";

fn embed_bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with(crate::embed::TOKEN_PREFIX))
        .map(str::to_string)
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with(crate::apikey::KEY_PREFIX))
        .map(str::to_string)
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        if !user.is_admin {
            return Err(ApiError::Forbidden);
        }
        if crate::account::admin_needs_2fa(state, &user).await {
            return Err(ApiError::Denied(ADMIN_2FA_REQUIRED.into()));
        }
        Ok(AdminUser(user))
    }
}

/// CSRF-Schutz für alle ändernden API-Aufrufe.
pub async fn csrf_guard(req: Request, next: Next) -> Response {
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    // API-Schlüssel schickt kein Browser automatisch mit – CSRF ist dort nicht möglich.
    let api_key = bearer(req.headers()).is_some() || embed_bearer(req.headers()).is_some();
    if mutating && !api_key && req.uri().path().starts_with("/api/") && req.headers().get("x-nexo-request").is_none() {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": "CSRF-Header fehlt"}))).into_response();
    }
    next.run(req).await
}

/// Cloudflare-Netze (https://www.cloudflare.com/ips/). Nur von hier wird `CF-Connecting-IP` geglaubt.
const CLOUDFLARE: &[&str] = &[
    "173.245.48.0/20", "103.21.244.0/22", "103.22.200.0/22", "103.31.4.0/22", "141.101.64.0/18", "108.162.192.0/18",
    "190.93.240.0/20", "188.114.96.0/20", "197.234.240.0/22", "198.41.128.0/17", "162.158.0.0/15", "104.16.0.0/13",
    "104.24.0.0/14", "172.64.0.0/13", "131.0.72.0/22", "2400:cb00::/32", "2606:4700::/32", "2803:f800::/32",
    "2405:b500::/32", "2405:8100::/32", "2a06:98c0::/29", "2c0f:f248::/32",
];

fn in_net(ip: std::net::IpAddr, net: &str) -> bool {
    use std::net::IpAddr;
    let Some((base, bits)) = net.split_once('/') else { return false };
    let (Ok(base), Ok(bits)) = (base.parse::<IpAddr>(), bits.parse::<u32>()) else { return false };
    match (ip, base) {
        (IpAddr::V4(a), IpAddr::V4(b)) => bits <= 32 && (u32::from(a) ^ u32::from(b)).checked_shr(32 - bits).unwrap_or(0) == 0,
        (IpAddr::V6(a), IpAddr::V6(b)) => bits <= 128 && (u128::from(a) ^ u128::from(b)).checked_shr(128 - bits).unwrap_or(0) == 0,
        _ => false,
    }
}

pub fn is_cloudflare(ip: std::net::IpAddr) -> bool {
    CLOUDFLARE.iter().any(|n| in_net(ip, n))
}

/// Echte Client-IP. Hinter dem lokalen Caddy steht die Verbindungs-IP in `X-Real-IP` (Caddy
/// überschreibt den Header immer, siehe `setup::caddy_site`). Kommt die Verbindung aus einem
/// Cloudflare-Netz, gilt die von Cloudflare gesetzte `CF-Connecting-IP`.
pub fn client_ip(addr: &SocketAddr, headers: &HeaderMap) -> String {
    let header_ip = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<std::net::IpAddr>().ok());
    if !addr.ip().is_loopback() {
        return addr.ip().to_string();
    }
    let peer = header_ip("x-real-ip").or_else(|| {
        headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).and_then(|v| v.trim().parse().ok())
    });
    match peer {
        Some(p) if is_cloudflare(p) => header_ip("cf-connecting-ip").unwrap_or(p).to_string(),
        Some(p) => p.to_string(),
        None => addr.ip().to_string(),
    }
}

/// Höchstens so viele Argon2-Berechnungen gleichzeitig (je ~19 MiB RAM) – schützt vor
/// Speicher-/CPU-Erschöpfung durch Login-Fluten.
pub(crate) static ARGON_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

/// Gesperrt, wenn für `key` schon `max` Fehlversuche im Zeitfenster vorliegen (zählt NICHT mit).
/// IPv6-Adressen je /64 zählen – ein Anschluss hat meist ein ganzes /64 und könnte sonst
/// mit jeder Adresse neu anfangen.
fn limiter_key(key: &str) -> std::borrow::Cow<'_, str> {
    match key.parse::<std::net::Ipv6Addr>() {
        Ok(a) if a.to_ipv4_mapped().is_none() => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3]).into()
        }
        _ => key.into(),
    }
}

pub(crate) fn is_limited(state: &AppState, key: &str, max: u32) -> ApiResult<()> {
    let map = state.login_limiter.lock().unwrap();
    match map.get(limiter_key(key).as_ref()) {
        Some((n, t)) if *n >= max && t.elapsed().as_secs() < ATTEMPT_WINDOW_SECS => Err(ApiError::TooManyRequests),
        _ => Ok(()),
    }
}

/// Zählt einen Fehlversuch (nur echte Fehlversuche – richtige Passwörter sperren nie aus).
pub(crate) fn record_failure(state: &AppState, keys: &[&str]) {
    let mut map = state.login_limiter.lock().unwrap();
    let now = Instant::now();
    if map.len() > 50_000 {
        map.retain(|_, (n, t)| *n > 1 && now.duration_since(*t).as_secs() < ATTEMPT_WINDOW_SECS);
    }
    for key in keys {
        let e = map.entry(limiter_key(key).into_owned()).or_insert((0, now));
        if now.duration_since(e.1).as_secs() >= ATTEMPT_WINDOW_SECS {
            *e = (0, now);
        }
        e.0 += 1;
    }
}

pub(crate) fn clear_limits(state: &AppState, keys: &[&str]) {
    let mut map = state.login_limiter.lock().unwrap();
    for key in keys {
        map.remove(*key);
    }
}

pub(crate) fn check_rate_limit(state: &AppState, key: &str) -> ApiResult<()> {
    let mut map = state.login_limiter.lock().unwrap();
    let now = Instant::now();
    map.retain(|_, (_, t)| now.duration_since(*t).as_secs() < ATTEMPT_WINDOW_SECS);
    let entry = map.entry(key.to_string()).or_insert((0, now));
    if entry.0 >= MAX_ATTEMPTS {
        return Err(ApiError::TooManyRequests);
    }
    entry.0 += 1;
    Ok(())
}

#[derive(Deserialize)]
pub struct LoginRequest {
    /// Benutzername oder E-Mail.
    login: String,
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Response> {
    let ip = client_ip(&addr, &headers);
    if req.login.len() > 254 || req.password.len() > 1024 {
        return Err(ApiError::BadRequest("Benutzername oder Passwort falsch".into()));
    }
    // Sperre pro IP (10 Fehlversuche) und – gegen verteilte Angriffe – pro Benutzername (100).
    // Gezählt werden nur Fehlversuche, damit niemand einen Benutzer von außen aussperren kann,
    // ohne ständig sehr viele Versuche zu schicken.
    let user_key = format!("user:{}", req.login.trim().to_lowercase());
    is_limited(&state, &ip, MAX_ATTEMPTS)?;
    is_limited(&state, &user_key, MAX_ATTEMPTS * 10)?;

    let row: Option<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT id, password_hash, disabled FROM users WHERE tenant_id = $1 AND (lower(username) = lower($2) OR lower(email) = lower($2))",
    )
    .bind(state.tenant_id)
    .bind(req.login.trim())
    .fetch_optional(&state.db)
    .await?;

    // Auch bei unbekanntem Benutzer einmal Argon2 rechnen, damit die Antwortzeit nichts verrät.
    let hash = row.as_ref().map(|r| r.1.clone());
    let password = req.password.clone();
    let _slot = ARGON_SLOTS.acquire().await.map_err(|e| anyhow::anyhow!(e))?;
    let ok = tokio::task::spawn_blocking(move || match hash {
        Some(h) => verify_password(&password, &h),
        None => {
            let _ = hash_password(&password);
            false
        }
    })
    .await
    .unwrap_or(false);
    drop(_slot);
    if !ok {
        record_failure(&state, &[&ip, &user_key]);
    }
    let Some((user_id, _, disabled)) = row.filter(|_| ok) else {
        return Err(ApiError::BadRequest("Benutzername oder Passwort falsch".into()));
    };
    if disabled {
        return Err(ApiError::Forbidden);
    }
    let (is_admin,): (bool,) = sqlx::query_as("SELECT is_admin FROM users WHERE id = $1").bind(user_id).fetch_one(&state.db).await?;
    if !is_admin && !crate::apikey::customer_login_allowed(&state).await {
        return Err(ApiError::Denied(CUSTOMER_LOGIN_OFF.into()));
    }

    // Zwei-Faktor-Anmeldung: Passwort war richtig, jetzt noch der Code (zweiter Schritt).
    let (two_factor,): (bool,) = sqlx::query_as("SELECT totp_enabled FROM users WHERE id = $1").bind(user_id).fetch_one(&state.db).await?;
    if two_factor {
        clear_limits(&state, &[&user_key]);
        let ticket = crate::account::challenge(&state, user_id).await?;
        return Ok(Json(serde_json::json!({ "two_factor": true, "ticket": ticket })).into_response());
    }
    let (token, cookie) = create_session(&state, user_id, &ip, &headers).await?;
    clear_limits(&state, &[&ip, &user_key]);
    state.audit(Some(user_id), None, "auth.login", serde_json::json!({ "ip": ip })).await;
    let user = user_from_token(&state, &token).await?;
    let mut resp = Json(user).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|e| anyhow::anyhow!(e))?);
    Ok(resp)
}

/// Legt eine Sitzung an und liefert (Token, Set-Cookie-Wert).
pub async fn create_session(state: &AppState, user_id: Uuid, ip: &str, headers: &HeaderMap) -> ApiResult<(String, String)> {
    let token = random_token(32);
    let demo = state.cfg.demo.is_some();
    let ip = if demo { "" } else { ip };
    let agent = if demo { String::new() } else { headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(255).collect::<String>() };
    sqlx::query(
        "INSERT INTO sessions (id, user_id, ip, user_agent, expires_at) VALUES ($1, $2, $3, $4, now() + make_interval(days => $5))",
    )
    .bind(sha256_hex(&token))
    .bind(user_id)
    .bind(ip)
    .bind(&agent)
    .bind(state.cfg.session_days as i32)
    .execute(&state.db)
    .await?;
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1").bind(user_id).execute(&state.db).await?;
    if !demo {
        if let Err(e) = login_alert(state, user_id, ip, &agent).await {
            tracing::warn!("Anmelde-Hinweis: {e}");
        }
    }
    let https = state.cfg.secure_cookies || headers.get("x-forwarded-proto").is_some_and(|v| v == "https");
    let cookie = format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        state.cfg.session_days * 86400,
        if https { "; Secure" } else { "" }
    );
    Ok((token, cookie))
}

/// Netz, aus dem angemeldet wurde: IPv4 /24, IPv6 /48 (wechselnde Adressen beim selben Anschluss
/// lösen so keine Warnung aus).
fn network_of(ip: &str) -> String {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v)) => {
            let o = v.octets();
            format!("{}.{}.{}.0/24", o[0], o[1], o[2])
        }
        Ok(std::net::IpAddr::V6(v)) => {
            let s = v.segments();
            format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2])
        }
        Err(_) => String::new(),
    }
}

/// Grobe Browser-Kennung ohne Versionsnummern (Updates lösen keine Warnung aus).
fn browser_of(agent: &str) -> String {
    let os = ["Windows", "Android", "iPhone", "iPad", "Mac OS", "Linux", "CrOS"].into_iter().find(|o| agent.contains(o)).unwrap_or("?");
    let br = ["Edg/", "OPR/", "Firefox/", "Chrome/", "Safari/"].into_iter().find(|b| agent.contains(b)).unwrap_or("?");
    format!("{os}|{br}")
}

/// Mail an Admins bei Anmeldung von einem neuen Gerät oder Netz. Die allererste Anmeldung
/// (Einrichtung) und Kunden lösen keine Mail aus.
async fn login_alert(state: &AppState, user_id: Uuid, ip: &str, agent: &str) -> ApiResult<()> {
    let Some((email, username, admin)) = sqlx::query_as::<_, (String, String, bool)>("SELECT email, username, is_admin FROM users WHERE id = $1").bind(user_id).fetch_optional(&state.db).await? else {
        return Ok(());
    };
    if !admin {
        return Ok(());
    }
    let fp = sha256_hex(&format!("{}|{}", network_of(ip), browser_of(agent)));
    let (known,): (i64,) = sqlx::query_as("SELECT count(*) FROM known_logins WHERE user_id = $1").bind(user_id).fetch_one(&state.db).await?;
    let new = sqlx::query("INSERT INTO known_logins (user_id, fingerprint) VALUES ($1, $2) ON CONFLICT (user_id, fingerprint) DO UPDATE SET last_seen = now() RETURNING (xmax = 0)")
        .bind(user_id)
        .bind(&fp)
        .fetch_one(&state.db)
        .await
        .map(|r| sqlx::Row::get::<bool, _>(&r, 0))?;
    // Alte Einträge vergessen (ein Jahr nicht benutzt).
    let _ = sqlx::query("DELETE FROM known_logins WHERE last_seen < now() - interval '365 days'").execute(&state.db).await;
    if !new || known == 0 || email.is_empty() {
        return Ok(());
    }
    let brand = crate::mail::brand(state);
    let when = chrono::Local::now().format("%d.%m.%Y um %H:%M Uhr");
    let agent_short: String = agent.chars().take(160).collect();
    let text = format!(
        "Hallo {username},\n\nin deinem Admin-Konto bei {brand} wurde sich am {when} von einem neuen Gerät oder Netz angemeldet.\n\nIP-Adresse: {ip}\nBrowser: {agent_short}\n\nWarst du das? Dann ist nichts zu tun.\n\nWarst du es nicht? Ändere sofort dein Passwort und beende unter „Mein Konto → Angemeldete Geräte“ alle anderen Sitzungen. Schalte außerdem die Zwei-Faktor-Anmeldung ein."
    );
    crate::mail::send_later(state, email, format!("{brand}: Neue Anmeldung in deinem Admin-Konto"), text);
    Ok(())
}

pub(crate) async fn user_from_token(state: &AppState, token: &str) -> ApiResult<CurrentUser> {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(&format!("{COOKIE}={token}")).map_err(|e| anyhow::anyhow!(e))?);
    user_from_headers(state, &headers).await
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = session_cookie(&headers) {
        sqlx::query("DELETE FROM sessions WHERE id = $1").bind(sha256_hex(&token)).execute(&state.db).await?;
    }
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_static("nexo_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"));
    Ok(resp)
}

pub async fn me(user: CurrentUser) -> Json<CurrentUser> {
    Json(user)
}

/// Legt einen Administrator an (CLI: `nexo-panel create-admin <benutzer> <email>`).
pub async fn create_admin(state: &AppState, username: &str, email: &str) -> anyhow::Result<String> {
    let password = random_token(12);
    let hash = hash_password(&password)?;
    sqlx::query("INSERT INTO users (id, tenant_id, email, username, password_hash, is_admin) VALUES ($1, $2, $3, $4, $5, true)")
        .bind(Uuid::now_v7())
        .bind(state.tenant_id)
        .bind(email)
        .bind(username)
        .bind(hash)
        .execute(&state.db)
        .await?;
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_ip_rules() {
        let lo: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-real-ip", "203.0.113.7".parse().unwrap());
        h.insert("cf-connecting-ip", "198.51.100.1".parse().unwrap());
        assert_eq!(client_ip(&lo, &h), "203.0.113.7"); // CF-Header von Nicht-Cloudflare wird ignoriert
        h.insert("x-real-ip", "162.158.1.2".parse().unwrap());
        assert_eq!(client_ip(&lo, &h), "198.51.100.1"); // echte Cloudflare-Verbindung
        let ext: SocketAddr = "203.0.113.9:5000".parse().unwrap();
        assert_eq!(client_ip(&ext, &h), "203.0.113.9"); // direkt (ohne Proxy): Header ignorieren
        assert!(is_cloudflare("2606:4700::1".parse().unwrap()) && !is_cloudflare("1.1.1.1".parse().unwrap()));
        assert!(in_net("10.1.2.3".parse().unwrap(), "10.0.0.0/8") && !in_net("11.0.0.1".parse().unwrap(), "10.0.0.0/8"));
    }
}
