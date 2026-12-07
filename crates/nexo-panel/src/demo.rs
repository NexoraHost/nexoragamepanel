//! Demo-Modus (`PANEL_DEMO=true`): öffentliche Vorführung des Panels.
//!
//! - Anmeldung ohne Passwort als Demo-Hoster oder Demo-Kunde (zwei feste Konten).
//! - Alles ist schreibgeschützt: Nur Anmelden/Abmelden und Start/Stopp/Neustart sind erlaubt.
//!   Konsolenbefehle, SFTP, Downloads (Backups, DB-Sicherung, Datenexport) sind gesperrt.
//! - Von Besuchern werden keine IP-Adressen oder Browser-Kennungen gespeichert.
//! - Ein Hintergrundjob startet gestoppte Server wieder und leert das Protokoll.
//! - Echte IP-Adressen (Panel, Nodes, Server) erscheinen in keiner Antwort, sondern Beispieladressen.

use crate::{
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const BLOCKED: &str = "In der Demo nicht möglich – hier kannst du dir alles ansehen, aber nichts ändern.";

#[derive(Clone)]
pub struct DemoConfig {
    pub admin: String,
    pub customer: String,
    /// Link im Hinweisband (z. B. zur Buchung oder Testlizenz).
    pub link: Option<String>,
}

impl DemoConfig {
    pub fn from_env() -> Option<Self> {
        if std::env::var("PANEL_DEMO").as_deref() != Ok("true") {
            return None;
        }
        let link = std::env::var("PANEL_DEMO_LINK").ok().map(|l| l.trim().to_string()).filter(|l| l.starts_with("https://") && l.len() < 300 && !l.contains(['"', '<', '>', ' ']));
        Some(Self {
            admin: nexo_common::env_or("PANEL_DEMO_ADMIN", "demo-admin"),
            customer: nexo_common::env_or("PANEL_DEMO_CUSTOMER", "demo-kunde"),
            link,
        })
    }
}

pub fn enabled(s: &AppState) -> bool {
    s.cfg.demo.is_some()
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/demo", get(info)).route("/api/auth/demo", post(login))
}

async fn info(State(s): State<AppState>) -> Json<Value> {
    match &s.cfg.demo {
        Some(d) => Json(json!({ "enabled": true, "link": d.link })),
        None => Json(json!({ "enabled": false })),
    }
}

#[derive(Deserialize)]
struct LoginReq {
    /// "admin" | "customer"
    role: String,
}

/// Anmeldungen je Adresse und Stunde (gegen massenhaft Sitzungen).
const PER_IP_HOUR: u32 = 30;
static ATTEMPTS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (u32, Instant)>>> = std::sync::LazyLock::new(Default::default);

async fn login(State(s): State<AppState>, connect: axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(req): Json<LoginReq>) -> ApiResult<Response> {
    let Some(d) = s.cfg.demo.clone() else { return Err(ApiError::NotFound) };
    let ip = crate::auth::client_ip(&connect.0, &headers);
    {
        let mut map = ATTEMPTS.lock().unwrap();
        map.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3600));
        let e = map.entry(ip).or_insert((0, Instant::now()));
        e.0 += 1;
        if e.0 > PER_IP_HOUR {
            return Err(ApiError::TooManyRequests);
        }
    }
    let username = match req.role.as_str() {
        "admin" => d.admin,
        "customer" => d.customer,
        _ => return Err(ApiError::BadRequest("Unbekannte Rolle".into())),
    };
    let user: Option<(uuid::Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE tenant_id = $1 AND lower(username) = lower($2) AND NOT disabled")
        .bind(s.tenant_id)
        .bind(&username)
        .fetch_optional(&s.db)
        .await?;
    let (user_id,) = user.ok_or_else(|| ApiError::Conflict(format!("Demo-Konto „{username}“ fehlt – bitte im Panel anlegen")))?;
    // Ohne IP und Browser-Kennung (create_session speichert im Demo-Modus keine).
    let (token, cookie) = crate::auth::create_session(&s, user_id, "", &headers).await?;
    let user = crate::auth::user_from_token(&s, &token).await?;
    let mut resp = Json(user).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|e| anyhow::anyhow!(e))?);
    Ok(resp)
}

/// Erlaubte Änderungen in der Demo (alles andere wird abgelehnt).
fn write_allowed(path: &str) -> bool {
    matches!(path, "/api/auth/login" | "/api/auth/logout" | "/api/auth/demo" | "/api/auth/2fa")
        // Rückkanal der Nodes (SFTP-Anmeldung lehnt `remote::sftp_auth` in der Demo selbst ab).
        || path.starts_with("/api/remote/")
        || (path.starts_with("/api/servers/") && path.ends_with("/power"))
}

/// Lesen, das in der Demo trotzdem gesperrt ist (Downloads, Datenexport).
fn read_blocked(path: &str) -> bool {
    path.starts_with("/api/admin/db-backups/file/") || path == "/api/account/export" || (path.starts_with("/api/servers/") && path.contains("/backups/") && path.ends_with("/download"))
}

pub async fn guard(State(s): State<AppState>, req: Request, next: Next) -> Response {
    if !enabled(&s) {
        return next.run(req).await;
    }
    let path = req.uri().path();
    let read = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let blocked = path.starts_with("/api/") && if read { read_blocked(path) } else { !write_allowed(path) };
    if blocked {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": BLOCKED, "demo": true }))).into_response();
    }
    let resp = next.run(req).await;
    hide_ips(&s, resp).await
}

/// Echte Adressen → Beispieladressen (203.0.113.x, nur für Dokumentation reserviert).
/// Gilt für JSON-Antworten; die Liste der Adressen wird jede Minute neu gelesen.
async fn hide_ips(s: &AppState, resp: Response) -> Response {
    let json = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"));
    if !json {
        return resp;
    }
    let ips = real_ips(s).await;
    if ips.is_empty() {
        return resp;
    }
    let (mut parts, body) = resp.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 32 * 1024 * 1024).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "interner Fehler" }))).into_response();
    };
    let text = String::from_utf8_lossy(&bytes);
    let out = mask(&text, &ips);
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, axum::body::Body::from(out))
}

static IPS: std::sync::LazyLock<std::sync::Mutex<(Vec<String>, Option<Instant>)>> = std::sync::LazyLock::new(Default::default);

async fn real_ips(s: &AppState) -> Vec<String> {
    {
        let c = IPS.lock().unwrap();
        if c.1.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return c.0.clone();
        }
    }
    let mut ips: Vec<String> = s.cfg.public_ips.iter().map(|i| i.to_string()).collect();
    let rows: Vec<(String,)> = sqlx::query_as("SELECT DISTINCT public_ip FROM nodes WHERE tenant_id = $1 UNION SELECT DISTINCT a.ip FROM allocations a JOIN nodes n ON n.id = a.node_id WHERE n.tenant_id = $1")
        .bind(s.tenant_id)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
    ips.extend(rows.into_iter().map(|r| r.0));
    ips.retain(|i| i.parse::<std::net::IpAddr>().is_ok_and(|a| !a.is_unspecified() && !a.is_loopback()));
    ips.sort_by_key(|i| std::cmp::Reverse(i.len()));
    ips.dedup();
    *IPS.lock().unwrap() = (ips.clone(), Some(Instant::now()));
    ips
}

/// Jede echte Adresse (als ganze Adresse, nicht als Teil einer längeren) ersetzen.
fn mask(text: &str, ips: &[String]) -> String {
    let mut out = text.to_string();
    for (n, ip) in ips.iter().enumerate() {
        let fake = if ip.contains(':') { format!("2001:db8::{}", n + 10) } else { format!("203.0.113.{}", n + 10) };
        let mut res = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(pos) = rest.find(ip.as_str()) {
            let before = rest[..pos].chars().next_back();
            let after = rest[pos + ip.len()..].chars().next();
            let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_hexdigit() || c == '.' || c == ':'));
            res.push_str(&rest[..pos]);
            res.push_str(if edge(before) && edge(after) || (edge(before) && after == Some(':') && !ip.contains(':')) { &fake } else { ip });
            rest = &rest[pos + ip.len()..];
        }
        res.push_str(rest);
        out = res;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn adressen_werden_ersetzt() {
        let ips = vec!["94.103.172.121".to_string(), "94.103.172.12".to_string()];
        assert_eq!(super::mask(r#"{"a":"94.103.172.121:25565","b":"94.103.172.12","c":"194.103.172.121"}"#, &ips), r#"{"a":"203.0.113.10:25565","b":"203.0.113.11","c":"194.103.172.121"}"#);
    }
}

/// Hält die Demo in Ordnung: gestoppte Server wieder starten (alle 10 Minuten),
/// Protokoll und alte Sitzungen leeren (stündlich).
pub async fn keeper(s: AppState) {
    if !enabled(&s) {
        return;
    }
    tokio::time::sleep(Duration::from_secs(120)).await;
    let mut round: u64 = 0;
    loop {
        let rows: Vec<(uuid::Uuid, uuid::Uuid)> =
            sqlx::query_as("SELECT id, node_id FROM servers WHERE tenant_id = $1 AND NOT suspended").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
        for (id, node_id) in rows {
            let Some(list) = s.node_status(node_id).await else { continue };
            let idstr = id.to_string();
            let Some(v) = list.iter().find(|v| v["id"].as_str() == Some(idstr.as_str())) else { continue };
            if v["state"] == "offline" && v["installed"] == true {
                if let Err(e) = crate::routes::ports::assign_port_vars(&s, id).await {
                    tracing::debug!(server = %id, "Demo: Ports: {e}");
                }
                if let Ok(node) = s.node(node_id).await {
                    if let Err(e) = node.post(&format!("/api/servers/{id}/power"), &json!({ "action": "start" })).await {
                        tracing::debug!(server = %id, "Demo: Start: {e}");
                    }
                }
            }
        }
        if round.is_multiple_of(6) {
            let _ = sqlx::query("DELETE FROM audit_log WHERE tenant_id = $1 AND created_at < now() - interval '1 day'").bind(s.tenant_id).execute(&s.db).await;
            let _ = sqlx::query("DELETE FROM sessions WHERE created_at < now() - interval '1 day'").execute(&s.db).await;
        }
        round += 1;
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}
