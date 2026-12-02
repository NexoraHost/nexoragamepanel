//! Gestaltung über das Branding hinaus: Spiel-Symbole je Vorlage und Ankündigungen.
//!
//! **Spiel-Symbole:** Jede Vorlage bekommt ein Symbol – eines der mitgelieferten, neutralen Symbole
//! in frei wählbarer Farbe (`builtin:<name>:<#farbe>`) oder ein eigenes Bild des Betreibers. Beim
//! Import wird anhand des Namens automatisch ein passendes Symbol gewählt. Original-Spielelogos
//! liefern wir bewusst nicht mit (Markenrechte der Hersteller).
//!
//! **Ankündigungen:** Banner für alle, nur Kunden oder nur Admins, optional mit Zeitraum
//! (z. B. geplante Wartung). Wartungshinweise lassen sich nicht wegklicken.

use crate::{
    auth::{AdminUser, CurrentUser},
    branding::sniff_image,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// Mitgelieferte Symbole (Namen wie im Frontend, dort auf Lucide-Symbole abgebildet).
pub const GAME_ICONS: &[&str] = &[
    "gamepad", "pickaxe", "axe", "sword", "swords", "crosshair", "target", "shield", "skull", "ghost", "castle", "mountain", "trees", "tent",
    "car", "rocket", "plane", "anchor", "factory", "cog", "flame", "zap", "bomb", "wand", "crown", "trophy", "dice", "bot", "radio", "music",
    "globe", "box",
];
const MAX_ICON: usize = 512 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/templates/{id}/icon", get(get_icon))
        .route("/api/admin/templates/{id}/icon", put(set_icon))
        .route("/api/admin/templates/{id}/icon/image", put(upload_icon))
        .route("/api/announcements", get(current_announcements))
        .route("/api/admin/announcements", get(list_announcements).post(create_announcement))
        .route("/api/admin/announcements/{id}", patch(update_announcement).delete(delete_announcement))
}

// ------------------------------------------------------------ Symbole ---

fn valid_builtin(v: &str) -> bool {
    let mut parts = v.splitn(3, ':');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some("builtin"), Some(name), Some(color)) if GAME_ICONS.contains(&name) && color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())
    )
}

/// Was die Oberfläche anzeigt: `builtin:…` unverändert, eigene Bilder als URL (mit Version).
pub fn icon_value(template_id: Option<Uuid>, icon: Option<&str>) -> Option<String> {
    let icon = icon?;
    if let Some(version) = icon.strip_prefix("upload:") {
        return template_id.map(|id| format!("/api/templates/{id}/icon?v={version}"));
    }
    valid_builtin(icon).then(|| icon.to_string())
}

/// Passendes Standardsymbol anhand des Vorlagennamens (beim Import).
pub fn auto_icon(name: &str) -> Option<String> {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    let (icon, color) = if has(&["minecraft", "paper", "spigot", "bukkit", "forge", "fabric", "bungee", "velocity", "purpur", "sponge", "bedrock", "nukkit", "pocketmine"]) {
        ("pickaxe", "#4ade80")
    } else if has(&["rust"]) {
        ("axe", "#f97316")
    } else if has(&["ark", "dinosaur"]) {
        ("mountain", "#a3e635")
    } else if has(&["valheim", "conan", "mordhau", "chivalry"]) {
        ("swords", "#60a5fa")
    } else if has(&["counter", "cs2", "csgo", "cs:go", "source", "insurgency", "squad", "arma", "battlefield", "hell let loose"]) {
        ("crosshair", "#facc15")
    } else if has(&["7 days", "7d2d", "dayz", "zomboid", "unturned", "scum"]) {
        ("skull", "#f87171")
    } else if has(&["terraria", "starbound", "don't starve", "dont starve", "core keeper", "stardew"]) {
        ("trees", "#34d399")
    } else if has(&["factorio", "satisfactory", "space engineers", "mindustry"]) {
        ("factory", "#fb923c")
    } else if has(&["palworld", "phasmophobia"]) {
        ("ghost", "#c084fc")
    } else if has(&["garry", "gmod", "s&box"]) {
        ("cog", "#38bdf8")
    } else if has(&["beamng", "assetto", "racing", "mta", "fivem", "redm", "gta", "samp", "ragemp"]) {
        ("car", "#f472b6")
    } else if has(&["teamspeak", "mumble", "ts3", "voice"]) {
        ("radio", "#94a3b8")
    } else if has(&["discord", "bot", "node.js", "nodejs", "python"]) {
        ("bot", "#818cf8")
    } else if has(&["space", "empyrion", "avorion", "kerbal"]) {
        ("rocket", "#22d3ee")
    } else {
        return None;
    };
    Some(format!("builtin:{icon}:{color}"))
}

async fn get_icon(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT content_type, data FROM template_icons WHERE template_id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (ct, data) = row.ok_or(ApiError::NotFound)?;
    let mut resp = data.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&ct).map_err(anyhow::Error::from)?);
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"));
    Ok(resp)
}

#[derive(Deserialize)]
struct IconReq {
    /// `builtin:<name>:<#farbe>` oder `null` = Standardsymbol.
    icon: Option<String>,
}

async fn set_icon(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<IconReq>) -> ApiResult<Json<Value>> {
    if let Some(v) = &req.icon {
        if !valid_builtin(v) {
            return Err(bad("Symbol: builtin:<name>:<#RRGGBB> mit einem der mitgelieferten Symbole"));
        }
    }
    let r = sqlx::query("UPDATE templates SET icon = $3 WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).bind(&req.icon).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    sqlx::query("DELETE FROM template_icons WHERE template_id = $1").bind(id).execute(&s.db).await?;
    s.audit(Some(admin.id), None, "template.icon", json!({ "template": id, "icon": req.icon })).await;
    Ok(Json(json!({ "icon": icon_value(Some(id), req.icon.as_deref()) })))
}

async fn upload_icon(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, body: Bytes) -> ApiResult<Json<Value>> {
    if body.is_empty() || body.len() > MAX_ICON {
        return Err(bad("Bild zu groß (max. 512 KB)"));
    }
    let ct = sniff_image(&body).filter(|ct| *ct != "image/x-icon").ok_or_else(|| bad("Nur PNG, JPEG, WebP oder SVG erlaubt"))?;
    let exists: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM templates WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    exists.ok_or(ApiError::NotFound)?;
    let version = Utc::now().timestamp_millis();
    let mut tx = s.db.begin().await?;
    sqlx::query(
        "INSERT INTO template_icons (template_id, tenant_id, content_type, data, updated_at) VALUES ($1, $2, $3, $4, now())
         ON CONFLICT (template_id) DO UPDATE SET content_type = EXCLUDED.content_type, data = EXCLUDED.data, updated_at = now()",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(ct)
    .bind(body.to_vec())
    .execute(&mut *tx)
    .await?;
    let icon = format!("upload:{version}");
    sqlx::query("UPDATE templates SET icon = $2 WHERE id = $1").bind(id).bind(&icon).execute(&mut *tx).await?;
    tx.commit().await?;
    s.audit(Some(admin.id), None, "template.icon", json!({ "template": id, "icon": "upload" })).await;
    Ok(Json(json!({ "icon": icon_value(Some(id), Some(&icon)) })))
}

// ------------------------------------------------------- Ankündigungen ---

type AnnRow = (Uuid, String, String, String, String, Option<DateTime<Utc>>, Option<DateTime<Utc>>, bool, DateTime<Utc>);
const ANN_COLS: &str = "id, title, body, level, audience, starts_at, ends_at, dismissible, created_at";

fn ann_json((id, title, body, level, audience, starts, ends, dismissible, created): AnnRow) -> Value {
    json!({ "id": id, "title": title, "body": body, "level": level, "audience": audience, "starts_at": starts, "ends_at": ends, "dismissible": dismissible, "created_at": created })
}

/// Aktuell sichtbare Ankündigungen für den angemeldeten Benutzer.
async fn current_announcements(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<AnnRow> = sqlx::query_as(&format!(
        "SELECT {ANN_COLS} FROM announcements
         WHERE tenant_id = $1 AND (starts_at IS NULL OR starts_at <= now()) AND (ends_at IS NULL OR ends_at > now())
           AND (audience = 'all' OR audience = CASE WHEN $2 THEN 'admins' ELSE 'customers' END)
         ORDER BY CASE level WHEN 'maintenance' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END, created_at DESC LIMIT 5"
    ))
    .bind(user.tenant_id)
    .bind(user.is_admin)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!(rows.into_iter().map(ann_json).collect::<Vec<_>>())))
}

async fn list_announcements(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<AnnRow> = sqlx::query_as(&format!("SELECT {ANN_COLS} FROM announcements WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT 200")).bind(s.tenant_id).fetch_all(&s.db).await?;
    Ok(Json(json!(rows.into_iter().map(ann_json).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct AnnReq {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default = "info")]
    level: String,
    #[serde(default = "all")]
    audience: String,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    #[serde(default = "yes")]
    dismissible: bool,
}
fn info() -> String {
    "info".into()
}
fn all() -> String {
    "all".into()
}
fn yes() -> bool {
    true
}

fn check_ann(r: &AnnReq) -> ApiResult<()> {
    if r.title.trim().is_empty() || r.title.chars().count() > 120 || r.body.chars().count() > 2000 {
        return Err(bad("Titel 1–120 Zeichen, Text bis 2000 Zeichen"));
    }
    if !matches!(r.level.as_str(), "info" | "success" | "warning" | "maintenance") || !matches!(r.audience.as_str(), "all" | "customers" | "admins") {
        return Err(bad("Art: info, success, warning, maintenance – Empfänger: all, customers, admins"));
    }
    if let (Some(a), Some(b)) = (r.starts_at, r.ends_at) {
        if b <= a {
            return Err(bad("Das Ende muss nach dem Beginn liegen"));
        }
    }
    Ok(())
}

async fn create_announcement(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<AnnReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    check_ann(&r)?;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO announcements (id, tenant_id, title, body, level, audience, starts_at, ends_at, dismissible) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(r.title.trim())
        .bind(r.body.trim())
        .bind(&r.level)
        .bind(&r.audience)
        .bind(r.starts_at)
        .bind(r.ends_at)
        // Wartungshinweise bleiben sichtbar.
        .bind(r.dismissible && r.level != "maintenance")
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "announcement.create", json!({ "announcement": id, "title": r.title })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn update_announcement(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<AnnReq>) -> ApiResult<StatusCode> {
    check_ann(&r)?;
    let res = sqlx::query(
        "UPDATE announcements SET title = $3, body = $4, level = $5, audience = $6, starts_at = $7, ends_at = $8, dismissible = $9 WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(r.title.trim())
    .bind(r.body.trim())
    .bind(&r.level)
    .bind(&r.audience)
    .bind(r.starts_at)
    .bind(r.ends_at)
    .bind(r.dismissible && r.level != "maintenance")
    .execute(&s.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "announcement.update", json!({ "announcement": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_announcement(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let res = sqlx::query("DELETE FROM announcements WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "announcement.delete", json!({ "announcement": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons() {
        assert_eq!(auto_icon("Paper").as_deref(), Some("builtin:pickaxe:#4ade80"));
        assert_eq!(auto_icon("Counter-Strike 2").as_deref(), Some("builtin:crosshair:#facc15"));
        assert_eq!(auto_icon("Irgendwas"), None);
        assert!(valid_builtin("builtin:pickaxe:#4ade80"));
        assert!(!valid_builtin("builtin:pickaxe:red"));
        assert!(!valid_builtin("builtin:<script>:#ffffff"));
        let id = Uuid::nil();
        assert_eq!(icon_value(Some(id), Some("upload:17")).as_deref(), Some("/api/templates/00000000-0000-0000-0000-000000000000/icon?v=17"));
        assert_eq!(icon_value(Some(id), Some("javascript:alert(1)")), None);
        for name in GAME_ICONS {
            assert!(valid_builtin(&format!("builtin:{name}:#123456")));
        }
    }
}
