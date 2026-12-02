//! Einbettbare Bausteine (Konsole, Dateimanager) für die Webseite des Betreibers.
//!
//! Ablauf: Die Webseite holt serverseitig (mit API-Schlüssel) einen Einbettungs-Token und gibt ihn
//! an den Browser des Kunden weiter. Der Token
//! - gilt nur für EINEN Server und nur für die freigegebenen Bereiche (console, power, files),
//! - läuft nach höchstens 60 Minuten ab,
//! - ist mit dem App-Schlüssel signiert (HMAC) und nicht fälschbar,
//! - handelt als Besitzer des Servers (alle normalen Prüfungen greifen, z. B. „gesperrt“).
//!
//! Der API-Schlüssel selbst gelangt nie in den Browser.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

pub const TOKEN_PREFIX: &str = "nxe_";
pub const SCOPES: &[&str] = &["console", "power", "files"];

#[derive(Serialize, Deserialize)]
struct Claims {
    /// Server
    s: Uuid,
    /// Besitzer zum Zeitpunkt der Ausstellung – wechselt der Server den Besitzer, ist der Token ungültig.
    o: Uuid,
    /// Bereiche
    sc: Vec<String>,
    /// Ablauf (Unix-Sekunden)
    e: i64,
}

fn mac(s: &AppState) -> Hmac<Sha256> {
    // Eigener Schlüssel abgeleitet vom App-Schlüssel (Zweckbindung „embed“).
    Hmac::<Sha256>::new_from_slice(&s.secrets.derive_key(b"nexoforge-embed-v1")).expect("HMAC-Schlüssel")
}

fn sign(s: &AppState, claims: &Claims) -> String {
    let body = B64.encode(serde_json::to_vec(claims).unwrap_or_default());
    let mut m = mac(s);
    m.update(body.as_bytes());
    format!("{TOKEN_PREFIX}{body}.{}", B64.encode(m.finalize().into_bytes()))
}

fn verify(s: &AppState, token: &str) -> Option<Claims> {
    let rest = token.strip_prefix(TOKEN_PREFIX)?;
    let (body, sig) = rest.split_once('.')?;
    let mut m = mac(s);
    m.update(body.as_bytes());
    m.verify_slice(&B64.decode(sig).ok()?).ok()?;
    let claims: Claims = serde_json::from_slice(&B64.decode(body).ok()?).ok()?;
    (claims.e > chrono::Utc::now().timestamp()).then_some(claims)
}

/// Welche Bereiche ein Pfad unter /api/servers/<id>/… braucht. `None` = mit Token nie erlaubt.
fn required_scope(sub: &str) -> Option<&'static str> {
    match sub {
        "" => Some(""), // Status lesen
        "console-ticket" | "command" => Some("console"),
        "power" => Some("power"),
        s if s.starts_with("files/") => Some("files"),
        _ => None, // z. B. sftp-password, reinstall, variables, embed-token
    }
}

/// Anmeldung per `Authorization: Bearer nxe_…` (aus dem `CurrentUser`-Extractor).
pub async fn authenticate(s: &AppState, token: &str, path: &str) -> ApiResult<CurrentUser> {
    let claims = verify(s, token).ok_or(ApiError::Unauthorized)?;
    // Pfad muss zu genau diesem Server gehören.
    let rest = path.strip_prefix("/api/servers/").ok_or(ApiError::Forbidden)?;
    let (id, sub) = rest.split_once('/').unwrap_or((rest, ""));
    if id.parse::<Uuid>().ok() != Some(claims.s) {
        return Err(ApiError::Forbidden);
    }
    let need = required_scope(sub).ok_or(ApiError::Forbidden)?;
    if !need.is_empty() && !claims.sc.iter().any(|x| x == need) {
        return Err(ApiError::Denied(format!("Token ohne Berechtigung „{need}“")));
    }
    let owner: Option<CurrentUser> = sqlx::query_as(
        "SELECT u.id, u.tenant_id, u.username, u.email, false AS is_admin FROM servers v JOIN users u ON u.id = v.owner_id
         WHERE v.id = $1 AND v.tenant_id = $2 AND v.owner_id = $3 AND NOT u.disabled",
    )
    .bind(claims.s)
    .bind(s.tenant_id)
    .bind(claims.o)
    .fetch_optional(&s.db)
    .await?;
    owner.ok_or(ApiError::Unauthorized)
}

// ---------------- CORS für freigegebene Webseiten ----------------

/// Normalisiert und prüft eine Webseiten-Adresse (Origin), z. B. `https://www.firma.de`.
pub fn normalize_origin(input: &str) -> Option<String> {
    let u = reqwest::Url::parse(input.trim()).ok()?;
    let host = u.host_str()?;
    let local = host == "localhost" || host == "127.0.0.1";
    if !(u.scheme() == "https" || (u.scheme() == "http" && local)) || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    if !matches!(u.path(), "" | "/") || u.query().is_some() || u.fragment().is_some() {
        return None;
    }
    Some(match u.port() {
        Some(p) => format!("{}://{}:{p}", u.scheme(), host.to_lowercase()),
        None => format!("{}://{}", u.scheme(), host.to_lowercase()),
    })
}

pub async fn load_origins(s: &AppState) {
    let row: Option<(Vec<String>,)> = sqlx::query_as("SELECT embed_origins FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
    *s.embed_origins.write().unwrap() = row.map(|(o,)| o).unwrap_or_default();
}

/// Erlaubt Aufrufe der Bausteine von freigegebenen Webseiten. Es werden NIE Cookies zugelassen
/// (`Allow-Credentials` fehlt) – fremde Seiten können also keine Panel-Sitzung missbrauchen,
/// sondern nur mit einem Einbettungs-Token arbeiten.
pub async fn cors(State(s): State<AppState>, req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    use axum::{
        http::{header, HeaderValue, Method, StatusCode},
        response::IntoResponse,
    };
    let path = req.uri().path();
    let relevant = path.starts_with("/api/servers/") || path == "/api/branding";
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_string);
    let Some(origin) = origin.filter(|_| relevant) else { return next.run(req).await };
    let allowed = path == "/api/branding" || s.embed_origins.read().unwrap().contains(&origin);
    if !allowed {
        return next.run(req).await; // ohne CORS-Header blockiert der Browser die Antwort
    }
    let add = |h: &mut axum::http::HeaderMap| {
        if let Ok(v) = HeaderValue::from_str(&origin) {
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        }
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type"));
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, OPTIONS"));
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    };
    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        add(resp.headers_mut());
        return resp;
    }
    let mut resp = next.run(req).await;
    add(resp.headers_mut());
    resp
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/servers/{id}/embed-token", post(create))
}

#[derive(Deserialize, Default)]
struct CreateReq {
    #[serde(default)]
    scopes: Option<Vec<String>>,
    /// Gültigkeit in Minuten (1–60, Standard 30).
    #[serde(default)]
    ttl_minutes: Option<i64>,
}

/// Nur mit API-Schlüssel (Webseite, serverseitig) – nie mit Sitzung oder Einbettungs-Token.
async fn create(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, body: Option<Json<CreateReq>>) -> ApiResult<Json<Value>> {
    if !user.username.starts_with("api:") {
        return Err(ApiError::Denied("Einbettungs-Tokens werden serverseitig mit einem API-Schlüssel erzeugt".into()));
    }
    let req = body.map(|b| b.0).unwrap_or_default();
    let scopes = req.scopes.unwrap_or_else(|| SCOPES.iter().map(|x| x.to_string()).collect());
    if scopes.iter().any(|x| !SCOPES.contains(&x.as_str())) {
        return Err(bad(format!("scopes: erlaubt sind {}", SCOPES.join(", "))));
    }
    let ttl = req.ttl_minutes.unwrap_or(30);
    if !(1..=60).contains(&ttl) {
        return Err(bad("ttl_minutes: 1–60"));
    }
    let (owner,): (Uuid,) = sqlx::query_as("SELECT owner_id FROM servers WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let exp = chrono::Utc::now().timestamp() + ttl * 60;
    let token = sign(&s, &Claims { s: id, o: owner, sc: scopes.clone(), e: exp });
    Ok(Json(json!({
        "token": token,
        "server_id": id,
        "scopes": scopes,
        "expires_at": chrono::DateTime::from_timestamp(exp, 0),
        "script_url": format!("{}/embed/nexoforge-embed.js", s.public_url()),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert_eq!(normalize_origin("https://WWW.Firma.de/").as_deref(), Some("https://www.firma.de"));
        assert_eq!(normalize_origin("https://firma.de:8443").as_deref(), Some("https://firma.de:8443"));
        assert_eq!(normalize_origin("http://localhost:3000").as_deref(), Some("http://localhost:3000"));
        assert!(normalize_origin("http://firma.de").is_none()); // nur HTTPS (außer lokal)
        assert!(normalize_origin("https://firma.de/pfad").is_none());
        assert!(normalize_origin("javascript:alert(1)").is_none());
        assert!(normalize_origin("*").is_none());
    }

    #[test]
    fn scope_rules() {
        assert_eq!(required_scope(""), Some(""));
        assert_eq!(required_scope("console-ticket"), Some("console"));
        assert_eq!(required_scope("power"), Some("power"));
        assert_eq!(required_scope("files/list"), Some("files"));
        assert_eq!(required_scope("sftp-password"), None);
        assert_eq!(required_scope("embed-token"), None);
        assert_eq!(required_scope("reinstall"), None);
        assert_eq!(required_scope("variables"), None);
    }
}
