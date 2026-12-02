//! E-Mail-Versand über den SMTP-Server des Hosters (Passwort vergessen, Einladungen, Konto nach Umzug).

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};
use lettre::{
    message::{header::ContentType, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new().route("/api/admin/mail", get(get_settings).put(put_settings)).route("/api/admin/mail/test", post(test))
}

#[derive(Clone)]
pub struct MailCfg {
    host: String,
    port: u16,
    security: String,
    username: String,
    password: Option<String>,
    from_address: String,
    from_name: String,
}

pub async fn config(s: &AppState) -> Option<MailCfg> {
    type Row = (String, i32, String, String, Option<String>, String, String);
    let row: Option<Row> =
        sqlx::query_as("SELECT host, port, security, username, password_enc, from_address, from_name FROM mail_settings WHERE tenant_id = $1")
            .bind(s.tenant_id)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
    let (host, port, security, username, enc, from_address, from_name) = row?;
    let password = match enc {
        Some(e) => Some(s.secrets.decrypt(&e).ok()?),
        None => None,
    };
    Some(MailCfg { host, port: port as u16, security, username, password, from_address, from_name })
}

/// Name, der in E-Mails erscheint (Design-Einstellung des Hosters, sonst Produktname).
pub fn brand(s: &AppState) -> String {
    let name = s.branding.read().unwrap().settings.name.clone();
    if name.trim().is_empty() { nexo_common::PRODUCT_NAME.to_string() } else { name }
}

/// HTML-Fassung im Design des Hosters (Name, Logo, Akzentfarbe). Inhalt wird maskiert;
/// Absätze aus Leerzeilen, Links werden zu einem Knopf.
pub fn html(s: &AppState, subject: &str, text: &str) -> String {
    let esc = |v: &str| v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let (brand, accent, logo) = {
        let b = s.branding.read().unwrap();
        let accent = b.settings.colors.get("accent").filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|x| x.is_ascii_hexdigit())).cloned().unwrap_or_else(|| "#6c8cff".into());
        let logo = b.assets.get("logo").map(|t| format!("{}/api/branding/logo?v={}", s.public_url(), t.timestamp_millis()));
        let name = if b.settings.name.trim().is_empty() { nexo_common::PRODUCT_NAME.to_string() } else { b.settings.name.clone() };
        (name, accent, logo)
    };
    let mut body = String::new();
    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        if (para.starts_with("https://") || para.starts_with("http://")) && !para.contains(char::is_whitespace) {
            body.push_str(&format!(
                r#"<p style="margin:24px 0"><a href="{u}" style="background:{accent};color:#ffffff;text-decoration:none;padding:12px 22px;border-radius:8px;font-weight:600;display:inline-block">{label}</a></p><p style="font-size:12px;color:#6b7280;word-break:break-all">{u}</p>"#,
                u = esc(para),
                label = if para.contains("/passwort/") { "Passwort festlegen" } else if para.contains("/einladung/") { "Einladung öffnen" } else { "Öffnen" }
            ));
        } else {
            body.push_str(&format!(r#"<p style="margin:0 0 14px;line-height:1.55">{}</p>"#, esc(para).replace('\n', "<br>")));
        }
    }
    let head = match logo {
        Some(l) => format!(r#"<img src="{}" alt="{}" style="max-height:40px">"#, esc(&l), esc(&brand)),
        None => format!(r#"<span style="font-size:18px;font-weight:700;color:{accent}">{}</span>"#, esc(&brand)),
    };
    format!(
        r#"<!doctype html><html><body style="margin:0;background:#f3f4f6;font-family:-apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;color:#111827"><table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td align="center" style="padding:32px 12px"><table role="presentation" width="560" cellpadding="0" cellspacing="0" style="max-width:560px;background:#ffffff;border-radius:12px;overflow:hidden"><tr><td style="padding:22px 28px;border-bottom:3px solid {accent}">{head}</td></tr><tr><td style="padding:28px"><h1 style="margin:0 0 18px;font-size:19px">{title}</h1>{body}</td></tr><tr><td style="padding:16px 28px;background:#f9fafb;font-size:12px;color:#6b7280">{brand}</td></tr></table></td></tr></table></body></html>"#,
        title = esc(subject),
        brand = esc(&brand),
    )
}

async fn send_with(cfg: &MailCfg, to: &str, subject: &str, text: &str, html: Option<String>) -> anyhow::Result<()> {
    let from_name = if cfg.from_name.is_empty() { None } else { Some(cfg.from_name.clone()) };
    let builder = Message::builder().from(Mailbox::new(from_name, cfg.from_address.parse()?)).to(Mailbox::new(None, to.parse()?)).subject(subject);
    let msg = match html {
        Some(h) => builder.multipart(MultiPart::alternative().singlepart(SinglePart::plain(text.to_string())).singlepart(SinglePart::html(h)))?,
        None => builder.header(ContentType::TEXT_PLAIN).body(text.to_string())?,
    };
    let builder = match cfg.security.as_str() {
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&cfg.host)?,
        "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.host)?,
        _ => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&cfg.host),
    };
    let mut builder = builder.port(cfg.port).timeout(Some(std::time::Duration::from_secs(20)));
    if !cfg.username.is_empty() {
        builder = builder.credentials(Credentials::new(cfg.username.clone(), cfg.password.clone().unwrap_or_default()));
    }
    builder.build().send(msg).await?;
    Ok(())
}

/// E-Mail senden (Klartext). Fehler werden protokolliert und zurückgegeben.
pub async fn send(s: &AppState, to: &str, subject: &str, text: &str) -> anyhow::Result<()> {
    let cfg = config(s).await.ok_or_else(|| anyhow::anyhow!("E-Mail-Versand ist nicht eingerichtet"))?;
    let res = send_with(&cfg, to, subject, text, Some(html(s, subject, text))).await;
    if let Err(e) = &res {
        tracing::warn!("E-Mail an {to} fehlgeschlagen: {e:#}");
    }
    res
}

/// Im Hintergrund senden (Antwortzeit verrät nichts, Anfrage wartet nicht auf den Mailserver).
pub fn send_later(s: &AppState, to: String, subject: String, text: String) {
    let s = s.clone();
    tokio::spawn(async move {
        let _ = send(&s, &to, &subject, &text).await;
    });
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let row: Option<(String, i32, String, String, bool, String, String)> = sqlx::query_as(
        "SELECT host, port, security, username, password_enc IS NOT NULL, from_address, from_name FROM mail_settings WHERE tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    Ok(Json(match row {
        Some((host, port, security, username, has_password, from_address, from_name)) => {
            json!({ "configured": true, "host": host, "port": port, "security": security, "username": username, "has_password": has_password, "from_address": from_address, "from_name": from_name })
        }
        None => json!({ "configured": false }),
    }))
}

#[derive(Deserialize)]
struct MailReq {
    host: String,
    port: u16,
    security: String,
    #[serde(default)]
    username: String,
    /// Leer = unverändert; `null` beim ersten Mal = kein Passwort.
    #[serde(default)]
    password: Option<String>,
    from_address: String,
    #[serde(default)]
    from_name: String,
    /// true = Einstellungen löschen (kein Versand mehr)
    #[serde(default)]
    remove: bool,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<MailReq>) -> ApiResult<StatusCode> {
    if r.remove {
        sqlx::query("DELETE FROM mail_settings WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    let host = r.host.trim();
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b)) {
        return Err(bad("SMTP-Server ungültig"));
    }
    if !matches!(r.security.as_str(), "starttls" | "tls" | "none") || r.port == 0 {
        return Err(bad("Verschlüsselung: starttls, tls oder none; Port angeben"));
    }
    if r.from_address.parse::<lettre::Address>().is_err() || r.from_name.len() > 100 || r.username.len() > 200 {
        return Err(bad("Absender-Adresse ungültig"));
    }
    let new_pw = r.password.as_deref().filter(|p| !p.is_empty());
    // Zugangsdaten nie unverschlüsselt übertragen (außer an einen Mailserver auf demselben Rechner).
    let local = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if r.security == "none" && !r.username.trim().is_empty() && !local {
        return Err(bad("Mit Benutzername/Passwort bitte starttls oder tls wählen"));
    }
    // Neuer Server oder Benutzer: gespeichertes Passwort nicht weiterverwenden (es ginge sonst an den neuen Server).
    let old: Option<(String, String, bool)> =
        sqlx::query_as("SELECT host, username, password_enc IS NOT NULL FROM mail_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    if let Some((oh, ou, had_pw)) = old {
        if had_pw && new_pw.is_none() && !r.username.trim().is_empty() && (oh != host || ou != r.username.trim()) {
            return Err(bad("Server oder Benutzer geändert – bitte das Passwort erneut eingeben"));
        }
    }
    let enc = match new_pw {
        Some(pw) => Some(s.secrets.encrypt(pw)?),
        None => None,
    };
    sqlx::query(
        "INSERT INTO mail_settings (tenant_id, host, port, security, username, password_enc, from_address, from_name) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (tenant_id) DO UPDATE SET host = $2, port = $3, security = $4, username = $5,
             password_enc = CASE WHEN $5 = '' THEN NULL ELSE COALESCE($6, mail_settings.password_enc) END,
             from_address = $7, from_name = $8, updated_at = now()",
    )
    .bind(s.tenant_id)
    .bind(host)
    .bind(r.port as i32)
    .bind(&r.security)
    .bind(r.username.trim())
    .bind(enc)
    .bind(r.from_address.trim())
    .bind(r.from_name.trim())
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "mail.settings", json!({ "host": host })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TestReq {
    to: String,
}

async fn test(AdminUser(_): AdminUser, State(s): State<AppState>, Json(r): Json<TestReq>) -> ApiResult<Json<Value>> {
    let brand = brand(&s);
    Ok(Json(match send(&s, r.to.trim(), &format!("Test-E-Mail von {brand}"), &format!("Hallo,\n\ndiese Test-E-Mail zeigt: Der E-Mail-Versand von {brand} funktioniert.\n")).await {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
    }))
}
