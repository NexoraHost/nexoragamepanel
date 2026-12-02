//! „Mein Konto“: Passwort/E-Mail ändern, Zwei-Faktor-Anmeldung (TOTP), Passwort vergessen.

use crate::{
    auth::{client_ip, clear_limits, create_session, hash_password, is_limited, record_failure, validate_password, verify_password, AdminUser, CurrentUser, ARGON_SLOTS},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use uuid::Uuid;

const STEP: u64 = 30;
const RECOVERY_CODES: usize = 10;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/account", get(me))
        .route("/api/account/password", put(change_password))
        .route("/api/account/email", put(change_email))
        .route("/api/account/2fa/setup", post(setup))
        .route("/api/account/2fa/enable", post(enable))
        .route("/api/account/2fa/disable", post(disable))
        .route("/api/account/2fa/recovery", post(new_recovery))
        .route("/api/auth/2fa", post(login_second_step))
        .route("/api/auth/options", get(options))
        .route("/api/auth/forgot", post(forgot))
        .route("/api/auth/reset", post(reset))
        .route("/api/admin/security", get(get_security).put(put_security))
}

// ---------------- TOTP (RFC 6238, SHA-1, 6 Stellen, 30 s) ----------------

fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("HMAC akzeptiert jede Schlüssellänge");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[19] & 0x0f) as usize;
    let v = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    v % 1_000_000
}

/// Prüft einen 6-stelligen Code (±1 Zeitschritt) und liefert den Zeitschritt.
fn totp_check(secret: &[u8], code: &str, now: u64) -> Option<u64> {
    let code = code.trim().replace(' ', "");
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let want: u32 = code.parse().ok()?;
    let step = now / STEP;
    // Konstante Laufzeit: alle drei Kandidaten vergleichen.
    let mut hit = None;
    for s in [step.saturating_sub(1), step, step + 1] {
        if subtle::ConstantTimeEq::ct_eq(&hotp(secret, s).to_be_bytes()[..], &want.to_be_bytes()[..]).into() {
            hit = Some(s);
        }
    }
    hit
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn recovery_codes() -> (Vec<String>, Vec<String>) {
    let plain: Vec<String> = (0..RECOVERY_CODES)
        .map(|_| {
            let t: String = random_token(24).chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).take(10).collect();
            format!("{}-{}", &t[..5], &t[5..10])
        })
        .collect();
    let hashed = plain.iter().map(|c| sha256_hex(c)).collect();
    (plain, hashed)
}

/// Code oder Wiederherstellungscode des Benutzers prüfen (verbraucht einen Wiederherstellungscode).
pub(crate) async fn check_second_factor(s: &AppState, user: Uuid, code: &str) -> ApiResult<bool> {
    let row: Option<(Option<String>, bool, Vec<String>, i64)> =
        sqlx::query_as("SELECT totp_secret_enc, totp_enabled, totp_recovery, totp_last_step FROM users WHERE id = $1").bind(user).fetch_optional(&s.db).await?;
    let Some((Some(enc), true, recovery, last)) = row else { return Ok(false) };
    // Falsche Codes je Konto begrenzen (Anmeldung, 2FA abschalten, Konto löschen) – unabhängig von IP und Ticket.
    let key = format!("2fa:{user}");
    crate::auth::is_limited(s, &key, 10)?;
    let ok = verify_second_factor(s, user, code, &enc, &recovery, last).await?;
    if !ok {
        crate::auth::record_failure(s, &[&key]);
    }
    Ok(ok)
}

async fn verify_second_factor(s: &AppState, user: Uuid, code: &str, enc: &str, recovery: &[String], last: i64) -> ApiResult<bool> {
    let secret = data_encoding::BASE32_NOPAD.decode(s.secrets.decrypt(enc)?.as_bytes()).map_err(|e| anyhow::anyhow!(e))?;
    if let Some(step) = totp_check(&secret, code, unix_now()) {
        // Jeder Code nur einmal (gegen mitgelesene Codes).
        let r = sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND totp_last_step < $2").bind(user).bind(step as i64).execute(&s.db).await?;
        return Ok(r.rows_affected() == 1 && (step as i64) > last);
    }
    let h = sha256_hex(code.trim().to_lowercase().as_str());
    if recovery.contains(&h) {
        let r = sqlx::query("UPDATE users SET totp_recovery = array_remove(totp_recovery, $2) WHERE id = $1 AND $2 = ANY(totp_recovery)").bind(user).bind(&h).execute(&s.db).await?;
        return Ok(r.rows_affected() == 1);
    }
    Ok(false)
}

// ---------------- Konto ----------------

pub(crate) fn no_api(user: &CurrentUser) -> ApiResult<()> {
    if user.username.starts_with("api:") {
        return Err(ApiError::Forbidden);
    }
    Ok(())
}

async fn password_ok(s: &AppState, user: Uuid, password: &str) -> ApiResult<bool> {
    if password.len() > 1024 {
        return Ok(false);
    }
    let (hash,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = $1").bind(user).fetch_one(&s.db).await?;
    let pw = password.to_string();
    let _slot = ARGON_SLOTS.acquire().await.map_err(|e| anyhow::anyhow!(e))?;
    Ok(tokio::task::spawn_blocking(move || verify_password(&pw, &hash)).await.unwrap_or(false))
}

/// Falsches Passwort zählt wie ein Fehlversuch beim Login (Sperre gegen Durchprobieren).
pub(crate) async fn require_password(s: &AppState, user: &CurrentUser, password: &str) -> ApiResult<()> {
    let key = format!("account:{}", user.id);
    is_limited(s, &key, 10)?;
    if !password_ok(s, user.id, password).await? {
        record_failure(s, &[&key]);
        return Err(bad("Passwort falsch"));
    }
    clear_limits(s, &[&key]);
    Ok(())
}

async fn me(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    let (enabled, recovery, require): (bool, i32, bool) = sqlx::query_as(
        "SELECT u.totp_enabled, cardinality(u.totp_recovery), COALESCE(p.require_2fa_admin, false) AND u.is_admin
         FROM users u LEFT JOIN panel_settings p ON p.tenant_id = u.tenant_id WHERE u.id = $1",
    )
    .bind(user.id)
    .fetch_one(&s.db)
    .await?;
    Ok(Json(json!({ "username": user.username, "email": user.email, "is_admin": user.is_admin, "two_factor": enabled, "recovery_left": recovery, "two_factor_required": require && !crate::demo::enabled(&s) })))
}

#[derive(Deserialize)]
struct PasswordReq {
    current: String,
    password: String,
}

async fn change_password(user: CurrentUser, State(s): State<AppState>, headers: HeaderMap, Json(r): Json<PasswordReq>) -> ApiResult<StatusCode> {
    no_api(&user)?;
    require_password(&s, &user, &r.current).await?;
    validate_password(&r.password)?;
    let pw = r.password.clone();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1").bind(user.id).bind(hash).execute(&s.db).await?;
    // Alle anderen Sitzungen abmelden (z. B. auf fremden Geräten), die aktuelle bleibt.
    let current = crate::auth::session_id(&headers).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id <> $2").bind(user.id).bind(current).execute(&s.db).await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(user.id).execute(&s.db).await?;
    s.audit(Some(user.id), None, "account.password", json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EmailReq {
    password: String,
    email: String,
}

async fn change_email(user: CurrentUser, State(s): State<AppState>, Json(r): Json<EmailReq>) -> ApiResult<StatusCode> {
    no_api(&user)?;
    require_password(&s, &user, &r.password).await?;
    let email = r.email.trim().to_lowercase();
    if email.parse::<lettre::Address>().is_err() || email.len() > 254 {
        return Err(bad("Bitte eine gültige E-Mail-Adresse angeben"));
    }
    let (taken,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM users WHERE tenant_id = $1 AND lower(email) = $2 AND id <> $3)")
        .bind(s.tenant_id)
        .bind(&email)
        .bind(user.id)
        .fetch_one(&s.db)
        .await?;
    if taken {
        return Err(bad("Diese E-Mail-Adresse wird schon verwendet"));
    }
    sqlx::query("UPDATE users SET email = $2 WHERE id = $1").bind(user.id).bind(&email).execute(&s.db).await?;
    s.audit(Some(user.id), None, "account.email", json!({})).await;
    // Hinweis an die bisherige Adresse – fällt eine Kontoübernahme so sofort auf.
    if !user.email.is_empty() && user.email != email && crate::mail::config(&s).await.is_some() {
        let brand = crate::mail::brand(&s);
        let (subject, text) = if s.branding.read().unwrap().settings.language == "en" {
            (format!("Your email address at {brand} was changed"), format!("The email address of your account “{}” was changed. If that was not you, contact support immediately.", user.username))
        } else {
            (format!("Deine E-Mail-Adresse bei {brand} wurde geändert"), format!("Die E-Mail-Adresse deines Kontos „{}“ wurde geändert. Warst du das nicht, wende dich bitte sofort an den Support.", user.username))
        };
        crate::mail::send_later(&s, user.email.clone(), subject, text);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PasswordOnly {
    password: String,
}

async fn setup(user: CurrentUser, State(s): State<AppState>, Json(r): Json<PasswordOnly>) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    require_password(&s, &user, &r.password).await?;
    let (enabled,): (bool,) = sqlx::query_as("SELECT totp_enabled FROM users WHERE id = $1").bind(user.id).fetch_one(&s.db).await?;
    if enabled {
        return Err(bad("Zwei-Faktor-Anmeldung ist schon aktiv"));
    }
    let mut raw = [0u8; 20];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut raw);
    let secret = data_encoding::BASE32_NOPAD.encode(&raw);
    sqlx::query("UPDATE users SET totp_secret_enc = $2 WHERE id = $1").bind(user.id).bind(s.secrets.encrypt(&secret)?).execute(&s.db).await?;
    let issuer = crate::mail::brand(&s);
    let enc = |v: &str| v.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let uri = format!("otpauth://totp/{}:{}?secret={secret}&issuer={}&algorithm=SHA1&digits=6&period=30", enc(&issuer), enc(&user.username), enc(&issuer));
    let qr = qrcode::QrCode::new(uri.as_bytes()).map_err(|e| anyhow::anyhow!(e))?;
    let svg = qr.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build();
    use base64::Engine;
    let qr_url = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg));
    Ok(Json(json!({ "secret": secret, "uri": uri, "qr": qr_url })))
}

#[derive(Deserialize)]
struct CodeReq {
    code: String,
}

async fn enable(user: CurrentUser, State(s): State<AppState>, headers: HeaderMap, Json(r): Json<CodeReq>) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    let key = format!("2fa-setup:{}", user.id);
    is_limited(&s, &key, 10)?;
    let row: (Option<String>, bool) = sqlx::query_as("SELECT totp_secret_enc, totp_enabled FROM users WHERE id = $1").bind(user.id).fetch_one(&s.db).await?;
    let (Some(enc), false) = row else { return Err(bad("Bitte zuerst einrichten")) };
    let secret = data_encoding::BASE32_NOPAD.decode(s.secrets.decrypt(&enc)?.as_bytes()).map_err(|e| anyhow::anyhow!(e))?;
    let Some(step) = totp_check(&secret, &r.code, unix_now()) else {
        record_failure(&s, &[&key]);
        return Err(bad("Code stimmt nicht – Uhrzeit des Handys prüfen und den aktuellen Code eingeben"));
    };
    let (plain, hashed) = recovery_codes();
    sqlx::query("UPDATE users SET totp_enabled = true, totp_recovery = $2, totp_last_step = $3 WHERE id = $1").bind(user.id).bind(&hashed).bind(step as i64).execute(&s.db).await?;
    // Andere Geräte abmelden – sie müssen sich nun mit zweitem Faktor neu anmelden.
    let current = crate::auth::session_id(&headers).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id <> $2").bind(user.id).bind(current).execute(&s.db).await?;
    s.audit(Some(user.id), None, "account.2fa_enable", json!({})).await;
    Ok(Json(json!({ "recovery_codes": plain })))
}

#[derive(Deserialize)]
struct DisableReq {
    password: String,
    code: String,
}

async fn disable(user: CurrentUser, State(s): State<AppState>, headers: HeaderMap, Json(r): Json<DisableReq>) -> ApiResult<StatusCode> {
    no_api(&user)?;
    require_password(&s, &user, &r.password).await?;
    let (required,): (bool,) = sqlx::query_as("SELECT COALESCE((SELECT require_2fa_admin FROM panel_settings WHERE tenant_id = $1), false)").bind(s.tenant_id).fetch_one(&s.db).await?;
    if required && user.is_admin {
        return Err(ApiError::Denied("Für Administratoren ist die Zwei-Faktor-Anmeldung Pflicht".into()));
    }
    if !check_second_factor(&s, user.id, &r.code).await? {
        return Err(bad("Code stimmt nicht"));
    }
    sqlx::query("UPDATE users SET totp_enabled = false, totp_secret_enc = NULL, totp_recovery = '{}' WHERE id = $1").bind(user.id).execute(&s.db).await?;
    let current = crate::auth::session_id(&headers).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id <> $2").bind(user.id).bind(current).execute(&s.db).await?;
    s.audit(Some(user.id), None, "account.2fa_disable", json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn new_recovery(user: CurrentUser, State(s): State<AppState>, Json(r): Json<PasswordOnly>) -> ApiResult<Json<Value>> {
    no_api(&user)?;
    require_password(&s, &user, &r.password).await?;
    let (plain, hashed) = recovery_codes();
    let res = sqlx::query("UPDATE users SET totp_recovery = $2 WHERE id = $1 AND totp_enabled").bind(user.id).bind(&hashed).execute(&s.db).await?;
    if res.rows_affected() == 0 {
        return Err(bad("Zwei-Faktor-Anmeldung ist nicht aktiv"));
    }
    Ok(Json(json!({ "recovery_codes": plain })))
}

// ---------------- Anmeldung: zweiter Schritt ----------------

/// Nach richtigem Passwort: Ticket für den zweiten Schritt (5 Minuten, höchstens 5 Versuche).
pub async fn challenge(s: &AppState, user: Uuid) -> ApiResult<String> {
    let ticket = random_token(32);
    sqlx::query("INSERT INTO login_challenges (id, user_id, expires_at) VALUES ($1, $2, now() + interval '5 minutes')").bind(sha256_hex(&ticket)).bind(user).execute(&s.db).await?;
    Ok(ticket)
}

#[derive(Deserialize)]
struct SecondStep {
    ticket: String,
    code: String,
}

async fn login_second_step(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<SecondStep>) -> ApiResult<Response> {
    let ip = client_ip(&addr, &headers);
    is_limited(&s, &ip, 10)?;
    let invalid = || ApiError::BadRequest("Code stimmt nicht oder die Anmeldung ist abgelaufen – bitte neu anmelden".into());
    if r.ticket.len() > 100 || r.code.len() > 40 {
        return Err(invalid());
    }
    let id = sha256_hex(&r.ticket);
    let row: Option<(Uuid, i32)> = sqlx::query_as("UPDATE login_challenges SET attempts = attempts + 1 WHERE id = $1 AND expires_at > now() RETURNING user_id, attempts")
        .bind(&id)
        .fetch_optional(&s.db)
        .await?;
    let Some((user_id, attempts)) = row else {
        record_failure(&s, &[&ip]);
        return Err(invalid());
    };
    if attempts > 5 {
        sqlx::query("DELETE FROM login_challenges WHERE id = $1").bind(&id).execute(&s.db).await?;
        return Err(invalid());
    }
    if !check_second_factor(&s, user_id, &r.code).await? {
        record_failure(&s, &[&ip]);
        return Err(invalid());
    }
    sqlx::query("DELETE FROM login_challenges WHERE id = $1").bind(&id).execute(&s.db).await?;
    let (is_admin, disabled): (bool, bool) = sqlx::query_as("SELECT is_admin, disabled FROM users WHERE id = $1").bind(user_id).fetch_one(&s.db).await?;
    if disabled {
        return Err(ApiError::Forbidden);
    }
    if !is_admin && !crate::apikey::customer_login_allowed(&s).await {
        return Err(ApiError::Denied(crate::auth::CUSTOMER_LOGIN_OFF.into()));
    }
    let (token, cookie) = create_session(&s, user_id, &ip, &headers).await?;
    clear_limits(&s, &[&ip]);
    s.audit(Some(user_id), None, "auth.login", json!({ "ip": ip, "two_factor": true })).await;
    let user = crate::auth::user_from_token(&s, &token).await?;
    let mut resp = Json(user).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|e| anyhow::anyhow!(e))?);
    Ok(resp)
}

// ---------------- Passwort vergessen ----------------

async fn options(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "password_reset": crate::mail::config(&s).await.is_some() }))
}

#[derive(Deserialize)]
struct ForgotReq {
    login: String,
}

/// Immer dieselbe Antwort – ob es das Konto gibt, verrät die Seite nicht.
async fn forgot(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<ForgotReq>) -> ApiResult<Json<Value>> {
    let ip = client_ip(&addr, &headers);
    let ip_key = format!("forgot:{ip}");
    let user_key = format!("forgot-user:{}", r.login.trim().to_lowercase());
    is_limited(&s, &ip_key, 5)?;
    record_failure(&s, &[&ip_key]);
    let done = Json(json!({ "ok": true }));
    if r.login.len() > 254 || is_limited(&s, &user_key, 3).is_err() {
        return Ok(done);
    }
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, username, email FROM users WHERE tenant_id = $1 AND (lower(username) = lower($2) OR lower(email) = lower($2)) AND NOT disabled AND email <> ''",
    )
    .bind(s.tenant_id)
    .bind(r.login.trim())
    .fetch_optional(&s.db)
    .await?;
    if let Some((user_id, username, email)) = row {
        record_failure(&s, &[&user_key]);
        send_reset(&s, user_id, &username, &email, false).await?;
    }
    Ok(done)
}

/// Link zum (Neu-)Setzen des Passworts schicken. `welcome` = neues Konto (z. B. nach Umzug), 7 Tage gültig.
pub async fn send_reset(s: &AppState, user_id: Uuid, username: &str, email: &str, welcome: bool) -> ApiResult<()> {
    let token = random_token(32);
    let days = if welcome { 7 } else { 0 };
    sqlx::query("INSERT INTO password_resets (id, user_id, expires_at) VALUES ($1, $2, now() + make_interval(days => $3, hours => $4))")
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(days)
        .bind(if welcome { 0 } else { 1 })
        .execute(&s.db)
        .await?;
    let brand = crate::mail::brand(s);
    let link = format!("{}/passwort/{token}", s.public_url());
    let (subject, text) = if welcome {
        (
            format!("Dein Konto bei {brand}"),
            format!("Hallo {username},\n\nfür dich wurde ein Konto bei {brand} eingerichtet. Lege hier dein Passwort fest (7 Tage gültig):\n\n{link}\n\nBenutzername: {username}\n"),
        )
    } else {
        (
            format!("Passwort zurücksetzen – {brand}"),
            format!("Hallo {username},\n\nüber diesen Link legst du ein neues Passwort fest (1 Stunde gültig):\n\n{link}\n\nDu hast das nicht angefordert? Dann ignoriere diese E-Mail – dein Passwort bleibt unverändert.\n"),
        )
    };
    crate::mail::send_later(s, email.to_string(), subject, text);
    Ok(())
}

#[derive(Deserialize)]
struct ResetReq {
    token: String,
    password: String,
}

async fn reset(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(r): Json<ResetReq>) -> ApiResult<Json<Value>> {
    let ip = client_ip(&addr, &headers);
    let key = format!("reset:{ip}");
    is_limited(&s, &key, 10)?;
    validate_password(&r.password)?;
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT user_id FROM password_resets WHERE id = $1 AND expires_at > now()").bind(sha256_hex(r.token.trim())).fetch_optional(&s.db).await?;
    let Some((user_id,)) = row else {
        record_failure(&s, &[&key]);
        return Err(bad("Der Link ist ungültig oder abgelaufen – bitte neu anfordern"));
    };
    let pw = r.password.clone();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1").bind(user_id).bind(hash).execute(&s.db).await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(user_id).execute(&s.db).await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(user_id).execute(&s.db).await?;
    s.audit(Some(user_id), None, "account.password_reset", json!({ "ip": ip })).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- Admin: Pflicht für Administratoren ----------------

async fn get_security(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let (required,): (bool,) = sqlx::query_as("SELECT COALESCE((SELECT require_2fa_admin FROM panel_settings WHERE tenant_id = $1), false)").bind(s.tenant_id).fetch_one(&s.db).await?;
    let (without,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE tenant_id = $1 AND is_admin AND NOT totp_enabled AND NOT disabled").bind(s.tenant_id).fetch_one(&s.db).await?;
    Ok(Json(json!({ "require_2fa_admin": required, "admins_without_2fa": without })))
}

#[derive(Deserialize)]
struct SecurityReq {
    require_2fa_admin: bool,
}

async fn put_security(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SecurityReq>) -> ApiResult<StatusCode> {
    if crate::routes::admin::is_api_key(&admin) {
        return Err(ApiError::Forbidden);
    }
    if r.require_2fa_admin {
        let (mine,): (bool,) = sqlx::query_as("SELECT totp_enabled FROM users WHERE id = $1").bind(admin.id).fetch_one(&s.db).await?;
        if !mine {
            return Err(bad("Richte zuerst für dich selbst die Zwei-Faktor-Anmeldung ein (Mein Konto)"));
        }
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, require_2fa_admin) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET require_2fa_admin = $2",
    )
    .bind(s.tenant_id)
    .bind(r.require_2fa_admin)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "security.require_2fa", json!({ "enabled": r.require_2fa_admin })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Für den Admin-Zugang: Ist 2FA Pflicht und für diesen Admin nicht aktiv?
pub async fn admin_needs_2fa(s: &AppState, user: &CurrentUser) -> bool {
    // Demo: Besucher können nichts einrichten (alles schreibgeschützt).
    if user.username.starts_with("api:") || crate::demo::enabled(s) {
        return false;
    }
    let row: Option<(bool,)> = sqlx::query_as(
        "SELECT COALESCE(p.require_2fa_admin, false) AND NOT u.totp_enabled FROM users u LEFT JOIN panel_settings p ON p.tenant_id = u.tenant_id WHERE u.id = $1",
    )
    .bind(user.id)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    row.is_some_and(|r| r.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 Anhang B (SHA-1, Schlüssel „12345678901234567890“), letzte 6 Stellen.
        let key = b"12345678901234567890";
        for (t, want) in [(59u64, 287082u32), (1111111109, 81804), (1111111111, 50471), (1234567890, 5924), (2000000000, 279037)] {
            assert_eq!(hotp(key, t / 30), want, "t={t}");
        }
        assert_eq!(totp_check(key, "287082", 59), Some(1));
        assert_eq!(totp_check(key, "287 082", 89), Some(1), "±1 Schritt, Leerzeichen erlaubt");
        assert_eq!(totp_check(key, "287082", 200), None);
        assert_eq!(totp_check(key, "abcdef", 59), None);
        let (plain, hashed) = recovery_codes();
        assert_eq!(plain.len(), 10);
        assert!(plain.iter().all(|c| c.len() == 11 && c.as_bytes()[5] == b'-'));
        assert_eq!(hashed[0], sha256_hex(&plain[0]));
    }
}
