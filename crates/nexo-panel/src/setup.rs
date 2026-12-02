//! Web-Einrichtungsassistent nach der Installation.
//!
//! Ablauf: Einrichtungscode (nur im Terminal sichtbar) → Domain (Pflicht, DNS muss auf diesen
//! Server zeigen) → Administrator → Abschluss (HTTPS über Caddy).
//!
//! Schutz: Ohne Code kein Zugriff (Brute-Force-Sperre, 40 Bit), Code ist 24 h gültig und nach
//! Abschluss wertlos. Nach dem Abschluss sind alle Einrichtungs-Endpunkte gesperrt.

use crate::{
    auth::{hash_password, validate_password},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use anyhow::{bail, Context, Result};
use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{net::IpAddr, path::Path, time::Instant};
use uuid::Uuid;

const SETUP_COOKIE: &str = "nexo_setup";
const CODE_ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/setup", get(status))
        .route("/api/setup/verify", post(verify))
        .route("/api/setup/probe", get(probe))
        .route("/api/setup/domain", post(domain))
        .route("/api/setup/admin", post(admin))
        .route("/api/setup/finish", post(finish))
}

pub async fn is_completed(s: &AppState) -> Result<bool> {
    let row: Option<(bool,)> = sqlx::query_as("SELECT completed FROM setup_state WHERE id = 1").fetch_optional(&s.db).await?;
    Ok(row.is_none_or(|(c,)| c))
}

fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// CLI `nexo-panel setup-code`: erzeugt einen neuen Einrichtungscode (alter wird ungültig).
pub async fn new_code(s: &AppState) -> Result<String> {
    if is_completed(s).await? {
        bail!("Die Einrichtung ist bereits abgeschlossen.");
    }
    let mut raw = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let chars: String = raw.iter().map(|b| CODE_ALPHABET[(*b as usize) % 32] as char).collect();
    let code = format!("{}-{}", &chars[..4], &chars[4..]);
    sqlx::query("UPDATE setup_state SET code_hash = $1, code_created_at = now() WHERE id = 1")
        .bind(sha256_hex(&normalize_code(&code)))
        .execute(&s.db)
        .await?;
    Ok(code)
}

#[derive(sqlx::FromRow)]
struct Row {
    completed: bool,
    domain: Option<String>,
    email: Option<String>,
}

async fn row(s: &AppState) -> ApiResult<Row> {
    Ok(sqlx::query_as("SELECT completed, domain, email FROM setup_state WHERE id = 1").fetch_one(&s.db).await?)
}

async fn admin_exists(s: &AppState) -> ApiResult<bool> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE tenant_id = $1 AND is_admin").bind(s.tenant_id).fetch_one(&s.db).await?;
    Ok(n > 0)
}

/// Prüft Einrichtungs-Sitzung (Cookie nach korrektem Code) und dass noch nicht abgeschlossen.
async fn guard(s: &AppState, headers: &HeaderMap) -> ApiResult<Row> {
    let r = row(s).await?;
    if r.completed {
        return Err(ApiError::Conflict("Die Einrichtung ist bereits abgeschlossen".into()));
    }
    let token = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(&format!("{SETUP_COOKIE}=")).map(str::to_string))
        .ok_or(ApiError::Unauthorized)?;
    let mut sessions = s.setup_sessions.lock().unwrap();
    sessions.retain(|_, exp| *exp > Instant::now());
    if !sessions.contains_key(&sha256_hex(&token)) {
        return Err(ApiError::Unauthorized);
    }
    Ok(r)
}

async fn status(State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let r = row(&s).await?;
    Ok(Json(json!({
        "required": !r.completed,
        "domain": if r.completed { None } else { r.domain },
        "server_ips": s.cfg.public_ips,
    })))
}

#[derive(Deserialize)]
struct VerifyReq {
    code: String,
}

async fn verify(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(req): Json<VerifyReq>) -> ApiResult<Response> {
    if is_completed(&s).await? {
        return Err(ApiError::Conflict("Die Einrichtung ist bereits abgeschlossen".into()));
    }
    // Pro IP 10 Fehlversuche, insgesamt 200 (40 Bit sind so nicht zu erraten). Gezählt werden
    // nur falsche Codes – Fremde können den Betreiber so nicht mit ein paar Versuchen aussperren.
    let ip_key = format!("setup-ip:{}", crate::auth::client_ip(&addr, &headers));
    crate::auth::is_limited(&s, &ip_key, 10)?;
    crate::auth::is_limited(&s, "setup-code", 200)?;
    let (hash, created): (Option<String>, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT code_hash, code_created_at FROM setup_state WHERE id = 1").fetch_one(&s.db).await?;
    let valid = hash.is_some_and(|h| h == sha256_hex(&normalize_code(&req.code))) && created.is_some_and(|c| chrono::Utc::now() - c < chrono::Duration::hours(24));
    if !valid {
        crate::auth::record_failure(&s, &[&ip_key, "setup-code"]);
        return Err(bad("Einrichtungscode falsch oder abgelaufen (neuen Code im Terminal: nexo-panel setup-code)"));
    }
    crate::auth::clear_limits(&s, &[&ip_key, "setup-code"]);
    let token = random_token(32);
    s.setup_sessions.lock().unwrap().insert(sha256_hex(&token), Instant::now() + std::time::Duration::from_secs(3600));
    let secure = headers.get("x-forwarded-proto").is_some_and(|v| v == "https");
    let cookie = format!("{SETUP_COOKIE}={token}; Path=/api/setup; HttpOnly; SameSite=Strict; Max-Age=3600{}", if secure { "; Secure" } else { "" });
    let mut resp = Json(json!({ "ok": true })).into_response();
    resp.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(anyhow::Error::from)?);
    Ok(resp)
}

/// Gültiger Domainname (kein IP, keine Ports, mindestens eine Ebene + TLD).
pub fn valid_domain(d: &str) -> bool {
    let re = regex::Regex::new(r"^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]$").unwrap();
    d.len() <= 253 && re.is_match(d)
}

fn valid_email(e: &str) -> bool {
    // Bewusst streng: die Adresse landet in der Caddy-Konfiguration (keine Anführungszeichen o. Ä.).
    let re = regex::Regex::new(r"^[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,253}\.[A-Za-z]{2,}$").unwrap();
    re.is_match(e)
}

#[derive(Deserialize)]
struct DomainReq {
    domain: String,
    email: String,
}

#[derive(Serialize)]
struct DnsCheck {
    ok: bool,
    resolves_to: Vec<IpAddr>,
    expected: Vec<IpAddr>,
    hint: Option<String>,
}

/// Kennung dieses Panels (abgeleitet vom App-Schlüssel, verrät nichts über ihn).
fn probe_id(s: &AppState) -> String {
    hex::encode(&s.secrets.derive_key(b"nexoforge-setup-probe-v1")[..16])
}

async fn probe(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "probe": probe_id(&s) }))
}

/// Kommt `https://<domain>` (bzw. `http://`) bei genau diesem Panel an?
async fn reaches_this_panel(s: &AppState, domain: &str) -> bool {
    let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).redirect(reqwest::redirect::Policy::limited(3)).build() else {
        return false;
    };
    let want = probe_id(s);
    for scheme in ["https", "http"] {
        let Ok(resp) = client.get(format!("{scheme}://{domain}/api/setup/probe")).send().await else { continue };
        if let Ok(v) = resp.json::<Value>().await {
            if v.get("probe").and_then(Value::as_str) == Some(want.as_str()) {
                return true;
            }
        }
    }
    false
}

async fn dns_check(s: &AppState, domain: &str) -> DnsCheck {
    let resolved: Vec<IpAddr> = match tokio::net::lookup_host((domain, 443)).await {
        Ok(addrs) => {
            let mut v: Vec<IpAddr> = addrs.map(|a| a.ip()).collect();
            v.sort();
            v.dedup();
            v
        }
        Err(_) => Vec::new(),
    };
    let expected = s.cfg.public_ips.clone();
    let direct = !resolved.is_empty() && resolved.iter().any(|ip| expected.contains(ip));
    // Hinter einem Proxy (z. B. Cloudflare, orange Wolke) zeigt der DNS auf den Proxy. Dann prüfen wir,
    // ob die Domain trotzdem bei genau diesem Panel ankommt.
    let via_proxy = !direct && !resolved.is_empty() && reaches_this_panel(s, domain).await;
    let ok = direct || via_proxy;
    let hint = if resolved.is_empty() {
        Some("Die Domain ist (noch) nicht im DNS eingetragen. Lege einen A-Eintrag auf die IP dieses Servers an; das kann einige Minuten dauern.".into())
    } else if via_proxy {
        Some("Die Domain läuft über einen Proxy (z. B. Cloudflare) und erreicht dieses Panel.".into())
    } else if !ok {
        Some("Die Domain zeigt auf eine andere IP. Passe den A-Eintrag an. Bei Cloudflare: Proxy kurz ausschalten (graue Wolke) oder sicherstellen, dass Port 80/443 zu diesem Server weitergeleitet wird.".into())
    } else {
        None
    };
    DnsCheck { ok, resolves_to: resolved, expected, hint }
}

async fn domain(State(s): State<AppState>, headers: HeaderMap, Json(req): Json<DomainReq>) -> ApiResult<Json<Value>> {
    guard(&s, &headers).await?;
    let domain = req.domain.trim().trim_end_matches('.').to_lowercase();
    let domain = domain.strip_prefix("https://").or_else(|| domain.strip_prefix("http://")).unwrap_or(&domain).trim_end_matches('/').to_string();
    if !valid_domain(&domain) {
        return Err(bad("Bitte eine gültige Domain eingeben, z. B. panel.deine-firma.de (ohne http:// und ohne IP)"));
    }
    if !valid_email(req.email.trim()) {
        return Err(bad("Bitte eine gültige E-Mail-Adresse eingeben (für Let's Encrypt und den Admin)"));
    }
    let check = dns_check(&s, &domain).await;
    if !check.ok {
        // Pflicht: Ohne passende Domain gibt es kein HTTPS und keinen sicheren Login.
        return Ok(Json(json!({ "ok": false, "dns": check })));
    }
    sqlx::query("UPDATE setup_state SET domain = $1, email = $2 WHERE id = 1").bind(&domain).bind(req.email.trim()).execute(&s.db).await?;
    s.site.set_domain(&domain);
    Ok(Json(json!({ "ok": true, "dns": check })))
}

#[derive(Deserialize)]
struct AdminReq {
    username: String,
    password: String,
}

async fn admin(State(s): State<AppState>, headers: HeaderMap, Json(req): Json<AdminReq>) -> ApiResult<Json<Value>> {
    let r = guard(&s, &headers).await?;
    if admin_exists(&s).await? {
        return Err(ApiError::Conflict("Es existiert bereits ein Administrator".into()));
    }
    let username = req.username.trim().to_string();
    if !(3..=32).contains(&username.len()) || !username.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(bad("Benutzername: 3–32 Zeichen, nur Buchstaben, Zahlen, . _ -"));
    }
    validate_password(&req.password)?;
    let email = r.email.ok_or_else(|| bad("Bitte zuerst die Domain festlegen"))?;
    let pw = req.password.clone();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, tenant_id, email, username, password_hash, is_admin) VALUES ($1, $2, $3, $4, $5, true)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(email.to_lowercase())
        .bind(&username)
        .bind(hash)
        .execute(&s.db)
        .await?;
    // Neue Panels: Zwei-Faktor-Anmeldung für Admins von Anfang an Pflicht (abschaltbar unter Einstellungen → Sicherheit & Datenschutz).
    sqlx::query("INSERT INTO panel_settings (tenant_id, require_2fa_admin) VALUES ($1, true) ON CONFLICT (tenant_id) DO UPDATE SET require_2fa_admin = true")
        .bind(s.tenant_id)
        .execute(&s.db)
        .await?;
    s.audit(Some(id), None, "setup.admin", json!({ "username": username })).await;
    Ok(Json(json!({ "ok": true })))
}

/// Datei, über die der root-Helfer (`nexo-panel apply-domain`) Caddy einrichtet.
#[derive(Serialize, Deserialize)]
pub struct DomainRequest {
    pub domain: String,
    pub email: String,
}

async fn finish(State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let r = guard(&s, &headers).await?;
    let (Some(domain), Some(email)) = (r.domain, r.email) else { return Err(bad("Domain fehlt")) };
    if !admin_exists(&s).await? {
        return Err(bad("Administrator fehlt"));
    }
    // Wunsch-Domain für den Caddy-Helfer ablegen (systemd-Pfad-Unit reagiert darauf).
    write_domain_request(&s.cfg.state_dir, &DomainRequest { domain: domain.clone(), email })?;
    sqlx::query("UPDATE setup_state SET completed = true, completed_at = now(), code_hash = NULL WHERE id = 1").execute(&s.db).await?;
    s.setup_sessions.lock().unwrap().clear();
    s.audit(None, None, "setup.completed", json!({ "domain": domain })).await;
    Ok(Json(json!({ "url": format!("https://{domain}") })))
}

/// CLI `nexo-panel setup-auto <domain> <email>`: Einrichtung ohne Browser (Automatisierung).
/// Gibt das Passwort des angelegten Administrators zurück.
pub async fn auto(s: &AppState, domain: &str, email: &str) -> Result<String> {
    if is_completed(s).await? {
        bail!("Die Einrichtung ist bereits abgeschlossen.");
    }
    let domain = domain.trim().to_lowercase();
    if !valid_domain(&domain) || !valid_email(email) {
        bail!("Ungültige Domain oder E-Mail");
    }
    let dns = dns_check(s, &domain).await;
    if !dns.ok {
        bail!("Domain {domain} zeigt nicht auf diesen Server ({}). {}", dns.resolves_to.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", "), dns.hint.unwrap_or_default());
    }
    sqlx::query("UPDATE setup_state SET domain = $1, email = $2 WHERE id = 1").bind(&domain).bind(email).execute(&s.db).await?;
    s.site.set_domain(&domain);
    let password = crate::auth::create_admin(s, "admin", email).await?;
    write_domain_request(&s.cfg.state_dir, &DomainRequest { domain, email: email.to_string() })?;
    sqlx::query("UPDATE setup_state SET completed = true, completed_at = now(), code_hash = NULL WHERE id = 1").execute(&s.db).await?;
    Ok(password)
}

fn write_domain_request(state_dir: &Path, req: &DomainRequest) -> Result<()> {
    let dir = state_dir.join("state");
    std::fs::create_dir_all(&dir).context("Statusverzeichnis")?;
    let tmp = dir.join("domain.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(req)?)?;
    std::fs::rename(&tmp, dir.join("domain.json"))?;
    Ok(())
}

// ---------------- root-Helfer: Caddy für die Domain einrichten ----------------

const CADDY_SITE: &str = "/etc/caddy/nexoforge.caddy";

/// Liest den Wunsch des Panels, prüft ihn streng und schreibt die Caddy-Konfiguration selbst
/// (das Panel kann so keine beliebige Webserver-Konfiguration einschleusen).
pub fn apply_domain(state_dir: &Path, dry_run: bool) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::io::Read;
    // O_NOFOLLOW: ein Symlink an dieser Stelle (z. B. auf eine Systemdatei) wird nicht gelesen.
    let mut raw = Vec::new();
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(state_dir.join("state/domain.json"))
        .context("Keine Domain angefordert")?
        .take(64 * 1024)
        .read_to_end(&mut raw)?;
    let req: DomainRequest = serde_json::from_slice(&raw)?;
    let domain = req.domain.to_lowercase();
    if !valid_domain(&domain) || !valid_email(&req.email) {
        bail!("Ungültige Domain oder E-Mail im Auftrag");
    }
    let config = caddy_site(&domain, &req.email);
    if dry_run {
        return Ok(config);
    }
    // Erst in eine Probedatei schreiben und prüfen – eine fehlerhafte Konfiguration darf Caddy
    // (und damit das Panel) nie lahmlegen.
    let tmp = format!("{CADDY_SITE}.neu");
    std::fs::write(&tmp, &config)?;
    let check = std::process::Command::new("caddy").args(["validate", "--adapter", "caddyfile", "--config", &tmp]).output()?;
    if !check.status.success() {
        let _ = std::fs::remove_file(&tmp);
        bail!("Caddy-Konfiguration ungültig: {}", String::from_utf8_lossy(&check.stderr));
    }
    let backup = std::fs::read(CADDY_SITE).ok();
    std::fs::rename(&tmp, CADDY_SITE)?;
    let full = std::process::Command::new("caddy").args(["validate", "--config", "/etc/caddy/Caddyfile"]).output()?;
    if !full.status.success() {
        if let Some(b) = backup {
            std::fs::write(CADDY_SITE, b)?;
        }
        bail!("Caddy-Konfiguration ungültig: {}", String::from_utf8_lossy(&full.stderr));
    }
    let reload = std::process::Command::new("systemctl").args(["reload-or-restart", "caddy"]).status()?;
    if !reload.success() {
        bail!("Caddy konnte nicht neu geladen werden");
    }
    Ok(config)
}

/// Caddy-Konfiguration des Panels. `X-Real-IP` wird IMMER mit der echten Verbindungs-IP
/// überschrieben – ein Client kann sich so keine fremde IP geben (wichtig für IP-Freigaben von
/// API-Schlüsseln und Sperren nach Fehlversuchen). Hinter Cloudflare wertet das Panel selbst
/// `CF-Connecting-IP` aus, aber nur, wenn die Verbindung wirklich aus einem Cloudflare-Netz kommt.
fn caddy_site(domain: &str, email: &str) -> String {
    format!(
        "# Von NexoraGamePanel verwaltet – Änderungen werden überschrieben.\n\
         {domain} {{\n\
         \ttls {email}\n\
         \tencode zstd gzip\n\
         \theader Strict-Transport-Security \"max-age=31536000\"\n\
         \treverse_proxy 127.0.0.1:8080 {{\n\t\theader_up X-Real-IP {{remote_host}}\n\t}}\n\
         }}\n\n\
         # Aufrufe über die IP auf die Domain umleiten\n\
         :80 {{\n\tredir https://{domain}{{uri}} permanent\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_validation() {
        assert!(valid_domain("panel.kunde.de"));
        assert!(valid_domain("93-184-216-34.sslip.io"));
        assert!(!valid_domain("93.184.216.34"));
        assert!(!valid_domain("localhost"));
        assert!(!valid_domain("panel.kunde.de:8080"));
        assert!(!valid_domain("panel.kunde.de {\n reverse_proxy evil"));
        assert!(!valid_domain("-x.de"));
        assert!(valid_email("admin@kunde.de"));
        assert!(!valid_email("admin@kunde"));
        assert!(!valid_email("\"x@kunde.de"));
        assert!(!valid_email("a`b@kunde.de"));
        let c = caddy_site("panel.kunde.de", "admin@kunde.de");
        assert!(c.contains("header_up X-Real-IP {remote_host}") && c.contains("tls admin@kunde.de"));
    }

    #[test]
    fn caddy_config_from_request() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("state")).unwrap();
        std::fs::write(dir.path().join("state/domain.json"), r#"{"domain":"panel.kunde.de","email":"a@kunde.de"}"#).unwrap();
        let cfg = apply_domain(dir.path(), true).unwrap();
        assert!(cfg.contains("panel.kunde.de {\n\ttls a@kunde.de"));
        assert!(cfg.contains("redir https://panel.kunde.de{uri}"));
        std::fs::write(dir.path().join("state/domain.json"), r#"{"domain":"x.de { }\nimport /etc/passwd","email":"a@kunde.de"}"#).unwrap();
        assert!(apply_domain(dir.path(), true).is_err());
    }

    #[test]
    fn code_normalization() {
        assert_eq!(normalize_code("k7f2-9qxm"), "K7F29QXM");
        assert_eq!(normalize_code(" K7F2 9QXM "), "K7F29QXM");
    }
}
