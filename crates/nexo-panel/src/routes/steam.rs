//! Steam-Konto des Hosters für Downloads.
//!
//! Manche Spiele lassen sich über SteamCMD nicht anonym laden, ein kostenloses Steam-Konto ohne
//! Käufe reicht aber (z. B. Arma 3). Der Hoster hinterlegt so ein Konto einmal; Kunden müssen dann
//! nichts eintragen.
//!
//! Sicherheit:
//! - Das Passwort liegt verschlüsselt in der Datenbank und wird nie wieder angezeigt.
//! - Nur Nodes holen es (Node-Token), und nur für einen Server auf genau diesem Node, dessen Gem
//!   eine Steam-Anmeldung vorsieht (`STEAM_USER`, keine Kunden-Lizenz-Variable) und bei dem der
//!   Kunde kein eigenes Konto eingetragen hat.
//! - Der Node gibt es nur an die Installation weiter, nie an den laufenden Gameserver (dort
//!   laufen Mods und Dateien des Kunden).
//! - Empfehlung an den Hoster: eigenes Zweitkonto ohne Käufe und ohne Steam Guard.

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    // Unter /api/admin/settings → für API-Schlüssel gesperrt (wie alle Einstellungen).
    Router::new()
        .route("/api/admin/settings/steam", get(get_settings).put(put_settings))
        .route("/api/remote/steam-account", post(for_install))
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT steam_user, steam_pass_enc FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (user, pass) = row.unwrap_or_default();
    Ok(Json(json!({ "user": user.unwrap_or_default(), "password_set": pass.is_some() })))
}

#[derive(Deserialize)]
struct PutSteam {
    user: String,
    /// Leer/fehlend: altes Passwort behalten.
    #[serde(default)]
    password: Option<String>,
}

fn valid_user(u: &str) -> bool {
    // Steam-Kontonamen: Buchstaben, Ziffern, Unterstrich (3–64 Zeichen).
    (3..=64).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<PutSteam>) -> ApiResult<StatusCode> {
    if crate::demo::enabled(&s) {
        return Err(bad(crate::demo::BLOCKED));
    }
    let user = req.user.trim();
    if user.is_empty() {
        // Konto entfernen.
        sqlx::query("UPDATE panel_settings SET steam_user = NULL, steam_pass_enc = NULL WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await?;
        s.audit(Some(admin.id), None, "settings.steam", json!({ "removed": true })).await;
        return Ok(StatusCode::NO_CONTENT);
    }
    if !valid_user(user) || user.eq_ignore_ascii_case("anonymous") {
        return Err(bad("Ungültiger Steam-Benutzername (Buchstaben, Ziffern, _ ; 3–64 Zeichen)"));
    }
    let password = req.password.as_deref().filter(|p| !p.is_empty());
    if let Some(p) = password {
        if p.len() > 256 || p.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(bad("Das Passwort darf keine Leer- oder Steuerzeichen enthalten"));
        }
    }
    let enc = password.map(|p| s.secrets.encrypt(p)).transpose()?;
    let (had,): (bool,) = sqlx::query_as("SELECT EXISTS(SELECT 1 FROM panel_settings WHERE tenant_id = $1 AND steam_pass_enc IS NOT NULL)").bind(s.tenant_id).fetch_one(&s.db).await?;
    if enc.is_none() && !had {
        return Err(bad("Bitte das Passwort des Steam-Kontos eintragen"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, steam_user, steam_pass_enc) VALUES ($1, $2, $3)
         ON CONFLICT (tenant_id) DO UPDATE SET steam_user = $2, steam_pass_enc = COALESCE($3, panel_settings.steam_pass_enc)",
    )
    .bind(s.tenant_id)
    .bind(user)
    .bind(enc)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "settings.steam", json!({ "user": user, "password_changed": password.is_some() })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Nutzt das Gem das Download-Konto des Hosters? Ja, wenn es `STEAM_USER` als normale Variable hat
/// (bei Kunden-Lizenz-Variablen muss der Kunde selbst ein Konto mit dem Spiel hinterlegen) und
/// der Kunde kein eigenes Konto eingetragen hat.
pub fn uses_hoster_account(t: &Template, env: &BTreeMap<String, String>) -> bool {
    let has = |name: &str| t.variables.iter().any(|v| v.env == name && !v.license);
    has("STEAM_USER") && has("STEAM_PASS") && env.get("STEAM_USER").is_none_or(|u| u.trim().is_empty() || u.trim().eq_ignore_ascii_case("anonymous"))
}

#[derive(Deserialize)]
struct ForInstall {
    server_id: Uuid,
}

/// Node holt das Konto für eine Installation.
async fn for_install(State(s): State<AppState>, headers: HeaderMap, Json(req): Json<ForInstall>) -> ApiResult<Json<Value>> {
    let node_id = crate::routes::remote::authenticate_node(&s, &headers).await?;
    let row: Option<(Option<Uuid>, Value)> = sqlx::query_as("SELECT template_id, env FROM servers WHERE id = $1 AND node_id = $2 AND tenant_id = $3")
        .bind(req.server_id)
        .bind(node_id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let (template_id, env) = row.ok_or(ApiError::NotFound)?;
    let data: Option<(Value,)> = match template_id {
        Some(tid) => sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?,
        None => None,
    };
    let template: Template = data.and_then(|(d,)| serde_json::from_value(d).ok()).ok_or(ApiError::NotFound)?;
    let env: BTreeMap<String, String> = serde_json::from_value(env).unwrap_or_default();
    if !uses_hoster_account(&template, &env) {
        return Err(ApiError::NotFound);
    }
    let acct: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT steam_user, steam_pass_enc FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    let Some((Some(user), Some(enc))) = acct else { return Err(ApiError::NotFound) };
    let password = s.secrets.decrypt(&enc)?;
    tracing::info!(server = %req.server_id, node = %node_id, "Steam-Download-Konto für Installation ausgegeben");
    Ok(Json(json!({ "user": user, "password": password })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl(license: bool) -> Template {
        serde_json::from_value(json!({
            "format": "nexoforge/v1", "name": "T", "startup": "./x", "stop": { "type": "signal", "value": "SIGINT" }, "images": [{ "image": "ghcr.io/a/b:c", "label": "x" }],
            "variables": [
                { "name": "U", "env": "STEAM_USER", "default": "", "user_viewable": true, "user_editable": true, "rules": ["nullable", "string"], "license": license },
                { "name": "P", "env": "STEAM_PASS", "default": "", "user_viewable": true, "user_editable": true, "rules": ["nullable", "string"], "license": license }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn hoster_account_only_without_customer_account() {
        let t = tpl(false);
        assert!(uses_hoster_account(&t, &BTreeMap::new()));
        assert!(uses_hoster_account(&t, &[("STEAM_USER".to_string(), "anonymous".to_string())].into()));
        assert!(!uses_hoster_account(&t, &[("STEAM_USER".to_string(), "kunde".to_string())].into()));
        // Kunden-Lizenz (Spiel muss gekauft sein): nie das Konto des Hosters.
        assert!(!uses_hoster_account(&tpl(true), &BTreeMap::new()));
    }

    #[test]
    fn steam_user_names() {
        assert!(valid_user("nexo_dl_01"));
        assert!(!valid_user("a b"));
        assert!(!valid_user("x"));
        assert!(!valid_user("name;rm"));
    }
}
