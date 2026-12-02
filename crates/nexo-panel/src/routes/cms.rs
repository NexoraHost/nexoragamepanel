//! CMS des Hosters: eigene Seiten im Panel (z. B. Startseite, Regeln, FAQ, Kontakt) aus
//! Bausteinen – ohne Code. Jede Seite hat einen Entwurf und eine veröffentlichte Fassung.
//!
//! Bewusst nur Informationsseiten: kein Preis-/Paket-Baustein, keine Formulare, keine Bestell-,
//! Zahl- oder Serveranlage-Funktionen – ein Shop gehört auf die Webseite des Hosters (Pro/Headless-API).
//!
//! Sicherheit: Es gibt bewusst keinen HTML-Baustein. Texte sind Markdown (sicher dargestellt),
//! Links nur http(s), relative Pfade oder mailto, Videos nur YouTube (nocookie) und Vimeo, die erst
//! nach einem Klick geladen werden. Alles ist pro Hoster (Mandant) getrennt.

use crate::{
    auth::{user_from_headers, AdminUser},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/cms/pages", get(admin_list).post(admin_create))
        .route("/api/admin/cms/pages/{id}", get(admin_get).put(admin_save).delete(admin_delete))
        .route("/api/admin/cms/pages/{id}/publish", post(admin_publish))
        .route("/api/admin/cms/pages/{id}/unpublish", post(admin_unpublish))
        .route("/api/admin/cms/assets", get(asset_list).post(asset_upload))
        .route("/api/admin/cms/assets/{id}", axum::routing::delete(asset_delete))
        .route("/api/cms/nav", get(nav))
        .route("/api/cms/pages/{slug}", get(page))
        .route("/api/cms/assets/{id}", get(asset_get))
}

const MAX_BLOCKS: usize = 60;
const MAX_PAGES: i64 = 100;
const MAX_ASSET: usize = 4 * 1024 * 1024;
const MAX_ASSETS: i64 = 300;
pub const ICONS: &[&str] = &[
    "file-text", "link", "life-buoy", "message-circle", "shopping-cart", "book-open", "globe", "mail", "headphones", "credit-card", "users", "megaphone",
    "server", "gamepad", "shield", "info", "star", "heart", "zap", "trophy", "rocket", "help-circle", "calendar", "map",
];

// ---------------------------------------------------------------- Bausteine ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Card {
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub button_label: String,
    #[serde(default)]
    pub button_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Faq {
    pub q: String,
    pub a: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Hero {
        title: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        button_label: String,
        #[serde(default)]
        button_url: String,
        #[serde(default)]
        image: Option<Uuid>,
        #[serde(default)]
        align: String,
    },
    Text {
        markdown: String,
    },
    Image {
        asset: Uuid,
        #[serde(default)]
        alt: String,
        #[serde(default)]
        caption: String,
        #[serde(default)]
        width: String,
    },
    Cards {
        #[serde(default)]
        title: String,
        #[serde(default)]
        columns: u8,
        items: Vec<Card>,
    },
    Faq {
        #[serde(default)]
        title: String,
        items: Vec<Faq>,
    },
    Button {
        label: String,
        url: String,
        #[serde(default)]
        style: String,
    },
    Video {
        url: String,
        #[serde(default)]
        title: String,
    },
    Notice {
        #[serde(default)]
        kind: String,
        text: String,
    },
    Divider {},
    Spacer {
        #[serde(default)]
        size: String,
    },
}

fn clean(s: &str, max: usize, field: &str) -> ApiResult<String> {
    let s = s.trim();
    if s.chars().count() > max {
        return Err(bad(format!("{field}: höchstens {max} Zeichen")));
    }
    if s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(bad(format!("{field}: ungültige Zeichen")));
    }
    Ok(s.to_string())
}

/// Erlaubte Link-Ziele: http(s), relative Pfade im Panel, mailto. Kein javascript: & Co.
pub fn url_ok(u: &str) -> bool {
    let u = u.trim();
    if u.is_empty() {
        return true;
    }
    if u.len() > 500 || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let l = u.to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && l.len() > 8
        || (u.starts_with('/') && !u.starts_with("//"))
        || (l.starts_with("mailto:") && u.contains('@'))
        || u.starts_with('#')
}

fn link(u: &str, field: &str) -> ApiResult<String> {
    let u = u.trim().to_string();
    if url_ok(&u) { Ok(u) } else { Err(bad(format!("{field}: Link muss mit https://, / oder mailto: beginnen"))) }
}

/// YouTube/Vimeo-Link → (Anbieter, Video-ID). Andere Anbieter sind nicht erlaubt.
pub fn video_id(url: &str) -> Option<(&'static str, String)> {
    let u = reqwest::Url::parse(url.trim()).ok()?;
    if u.scheme() != "https" {
        return None;
    }
    let host = u.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    let id_ok = |s: &str, max: usize| !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    match host {
        "youtube.com" | "youtube-nocookie.com" => {
            let id = u.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.to_string()).or_else(|| {
                let p: Vec<&str> = u.path_segments()?.collect();
                matches!(p.first(), Some(&"embed") | Some(&"shorts") | Some(&"live")).then(|| p.get(1).map(|s| s.to_string())).flatten()
            })?;
            id_ok(&id, 20).then_some(("youtube", id))
        }
        "youtu.be" => {
            let id = u.path_segments()?.next()?.to_string();
            id_ok(&id, 20).then_some(("youtube", id))
        }
        "vimeo.com" | "player.vimeo.com" => {
            let id = u.path_segments()?.rev().find(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))?.to_string();
            (id.len() <= 15).then_some(("vimeo", id))
        }
        _ => None,
    }
}

fn icon(i: &str) -> String {
    if ICONS.contains(&i) { i.to_string() } else { String::new() }
}

/// Prüft und bereinigt alle Bausteine einer Seite.
pub fn validate_blocks(blocks: Vec<Block>, assets: &[Uuid]) -> ApiResult<Vec<Block>> {
    if blocks.len() > MAX_BLOCKS {
        return Err(bad(format!("Höchstens {MAX_BLOCKS} Bausteine pro Seite")));
    }
    let asset = |id: &Uuid| if assets.contains(id) { Ok(*id) } else { Err(bad("Bild nicht gefunden – bitte neu auswählen")) };
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        out.push(match b {
            Block::Hero { title, text, button_label, button_url, image, align } => Block::Hero {
                title: clean(&title, 150, "Titel")?,
                text: clean(&text, 1000, "Untertitel")?,
                button_label: clean(&button_label, 60, "Button")?,
                button_url: link(&button_url, "Button-Link")?,
                image: image.as_ref().map(asset).transpose()?,
                align: if align == "left" { "left".into() } else { "center".into() },
            },
            Block::Text { markdown } => Block::Text { markdown: clean(&markdown, 20_000, "Text")? },
            Block::Image { asset: a, alt, caption, width } => Block::Image {
                asset: asset(&a)?,
                alt: clean(&alt, 200, "Alternativtext")?,
                caption: clean(&caption, 300, "Bildunterschrift")?,
                width: if matches!(width.as_str(), "full" | "narrow") { width } else { "wide".into() },
            },
            Block::Cards { title, columns, items } => {
                if items.is_empty() || items.len() > 12 {
                    return Err(bad("Karten: 1 bis 12 Einträge"));
                }
                Block::Cards {
                    title: clean(&title, 150, "Überschrift")?,
                    columns: columns.clamp(1, 4),
                    items: items
                        .into_iter()
                        .map(|c| {
                            Ok(Card {
                                icon: icon(&c.icon),
                                title: clean(&c.title, 120, "Kartentitel")?,
                                text: clean(&c.text, 2000, "Kartentext")?,
                                button_label: clean(&c.button_label, 60, "Button")?,
                                button_url: link(&c.button_url, "Button-Link")?,
                            })
                        })
                        .collect::<ApiResult<_>>()?,
                }
            }
            Block::Faq { title, items } => {
                if items.is_empty() || items.len() > 60 {
                    return Err(bad("FAQ: 1 bis 60 Fragen"));
                }
                Block::Faq {
                    title: clean(&title, 150, "Überschrift")?,
                    items: items.into_iter().map(|f| Ok(Faq { q: clean(&f.q, 300, "Frage")?, a: clean(&f.a, 5000, "Antwort")? })).collect::<ApiResult<_>>()?,
                }
            }
            Block::Button { label, url, style } => Block::Button {
                label: clean(&label, 60, "Button")?,
                url: link(&url, "Button-Link")?,
                style: if style == "secondary" { "secondary".into() } else { "primary".into() },
            },
            Block::Video { url, title } => {
                video_id(&url).ok_or_else(|| bad("Video: nur Links von YouTube oder Vimeo (https)"))?;
                Block::Video { url: url.trim().to_string(), title: clean(&title, 150, "Videotitel")? }
            }
            Block::Notice { kind, text } => Block::Notice {
                kind: if matches!(kind.as_str(), "ok" | "warn" | "error") { kind } else { "info".into() },
                text: clean(&text, 2000, "Hinweis")?,
            },
            Block::Divider {} => Block::Divider {},
            Block::Spacer { size } => Block::Spacer { size: if matches!(size.as_str(), "small" | "large") { size } else { "medium".into() } },
        });
    }
    if serde_json::to_vec(&out).map(|v| v.len()).unwrap_or(usize::MAX) > 512 * 1024 {
        return Err(bad("Seite ist zu groß"));
    }
    Ok(out)
}

/// Entfernte Bausteine (früher „prices“) aus gespeicherten Seiten ausblenden.
const REMOVED_BLOCKS: &[&str] = &["prices"];

fn without_removed(blocks: &Value) -> Value {
    let mut v = blocks.clone();
    if let Some(list) = v.as_array_mut() {
        list.retain(|b| !b["type"].as_str().is_some_and(|t| REMOVED_BLOCKS.contains(&t)));
    }
    v
}

/// Videos für die Anzeige: Anbieter + ID mitliefern (eingebettet wird nur nach Klick).
pub fn render(blocks: &Value) -> Value {
    let mut v = without_removed(blocks);
    if let Some(list) = v.as_array_mut() {
        for b in list {
            if b["type"] == "video" {
                if let Some((p, id)) = b["url"].as_str().and_then(video_id) {
                    b["provider"] = json!(p);
                    b["video_id"] = json!(id);
                }
            }
        }
    }
    v
}

// -------------------------------------------------------------- Verwaltung ---

#[derive(sqlx::FromRow)]
struct PageRow {
    id: Uuid,
    slug: String,
    title: String,
    icon: String,
    visibility: String,
    in_menu: bool,
    on_login: bool,
    sort: i32,
    draft: Value,
    published: Option<Value>,
    published_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

const PAGE_COLS: &str = "id, slug, title, icon, visibility, in_menu, on_login, sort, draft, published, published_at, updated_at";

fn page_json(p: &PageRow, with_blocks: bool) -> Value {
    let mut v = json!({
        "id": p.id, "slug": p.slug, "title": p.title, "icon": p.icon, "visibility": p.visibility, "in_menu": p.in_menu,
        "on_login": p.on_login, "sort": p.sort, "published_at": p.published_at, "updated_at": p.updated_at,
        "published": p.published.is_some(),
        "changed": p.published.as_ref().is_some_and(|x| x != &p.draft),
    });
    if with_blocks {
        v["draft"] = without_removed(&p.draft);
    }
    v
}

async fn admin_list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<PageRow> = sqlx::query_as(&format!("SELECT {PAGE_COLS} FROM cms_pages WHERE tenant_id = $1 ORDER BY sort, title")).bind(s.tenant_id).fetch_all(&s.db).await?;
    Ok(Json(json!(rows.iter().map(|p| page_json(p, false)).collect::<Vec<_>>())))
}

async fn load(s: &AppState, id: Uuid) -> ApiResult<PageRow> {
    sqlx::query_as(&format!("SELECT {PAGE_COLS} FROM cms_pages WHERE id = $1 AND tenant_id = $2")).bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?.ok_or(ApiError::NotFound)
}

async fn admin_get(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    Ok(Json(page_json(&load(&s, id).await?, true)))
}

#[derive(Deserialize)]
struct PageReq {
    title: String,
    slug: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    visibility: String,
    #[serde(default)]
    in_menu: bool,
    #[serde(default)]
    on_login: bool,
    #[serde(default)]
    sort: i32,
    #[serde(default)]
    blocks: Vec<Block>,
}

fn slug_ok(s: &str) -> bool {
    (1..=63).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-')
}

async fn asset_ids(s: &AppState) -> ApiResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT id FROM cms_assets WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?)
}

struct Meta {
    title: String,
    slug: String,
    icon: String,
    visibility: String,
}

fn meta(r: &PageReq) -> ApiResult<Meta> {
    let title = clean(&r.title, 80, "Seitentitel")?;
    if title.is_empty() {
        return Err(bad("Seitentitel fehlt"));
    }
    let slug = r.slug.trim().to_lowercase();
    if !slug_ok(&slug) {
        return Err(bad("Adresse: nur a–z, 0–9 und „-“ (z. B. regeln)"));
    }
    let icon = if ICONS.contains(&r.icon.as_str()) { r.icon.clone() } else { "file-text".into() };
    let visibility = if r.visibility == "public" { "public".into() } else { "customers".into() };
    Ok(Meta { title, slug, icon, visibility })
}

async fn admin_create(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<PageReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let m = meta(&r)?;
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM cms_pages WHERE tenant_id = $1").bind(s.tenant_id).fetch_one(&s.db).await?;
    if count >= MAX_PAGES {
        return Err(bad(format!("Höchstens {MAX_PAGES} Seiten")));
    }
    let blocks = validate_blocks(r.blocks, &asset_ids(&s).await?)?;
    let id = Uuid::now_v7();
    let res = sqlx::query(
        "INSERT INTO cms_pages (id, tenant_id, slug, title, icon, visibility, in_menu, on_login, sort, draft) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&m.slug)
    .bind(&m.title)
    .bind(&m.icon)
    .bind(&m.visibility)
    .bind(r.in_menu)
    .bind(r.on_login)
    .bind(r.sort)
    .bind(json!(blocks))
    .execute(&s.db)
    .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(ApiError::Conflict("Diese Adresse gibt es schon".into()));
        }
    }
    res?;
    s.audit(Some(admin.id), None, "cms.create", json!({ "page": id, "slug": m.slug })).await;
    Ok((StatusCode::CREATED, Json(page_json(&load(&s, id).await?, true))))
}

async fn admin_save(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<PageReq>) -> ApiResult<Json<Value>> {
    let m = meta(&r)?;
    let blocks = validate_blocks(r.blocks, &asset_ids(&s).await?)?;
    let res = sqlx::query(
        "UPDATE cms_pages SET slug = $3, title = $4, icon = $5, visibility = $6, in_menu = $7, on_login = $8, sort = $9, draft = $10, updated_at = now()
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&m.slug)
    .bind(&m.title)
    .bind(&m.icon)
    .bind(&m.visibility)
    .bind(r.in_menu)
    .bind(r.on_login)
    .bind(r.sort)
    .bind(json!(blocks))
    .execute(&s.db)
    .await;
    match res {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Err(ApiError::Conflict("Diese Adresse gibt es schon".into())),
        Ok(r) if r.rows_affected() == 0 => return Err(ApiError::NotFound),
        r => {
            r?;
        }
    }
    s.audit(Some(admin.id), None, "cms.save", json!({ "page": id })).await;
    Ok(Json(page_json(&load(&s, id).await?, true)))
}

async fn admin_publish(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let r = sqlx::query("UPDATE cms_pages SET published = draft, published_at = now() WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "cms.publish", json!({ "page": id })).await;
    Ok(Json(page_json(&load(&s, id).await?, true)))
}

async fn admin_unpublish(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let r = sqlx::query("UPDATE cms_pages SET published = NULL, published_at = NULL WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "cms.unpublish", json!({ "page": id })).await;
    Ok(Json(page_json(&load(&s, id).await?, true)))
}

async fn admin_delete(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM cms_pages WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "cms.delete", json!({ "page": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ Bilder ---

async fn asset_list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<(Uuid, String, String, i32, DateTime<Utc>)> =
        sqlx::query_as("SELECT id, name, content_type, length(data), created_at FROM cms_assets WHERE tenant_id = $1 ORDER BY created_at DESC").bind(s.tenant_id).fetch_all(&s.db).await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, name, ct, size, at)| json!({ "id": id, "name": name, "content_type": ct, "size": size, "created_at": at, "url": format!("/api/cms/assets/{id}") }))
        .collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct UploadQ {
    #[serde(default)]
    name: String,
}

async fn asset_upload(AdminUser(admin): AdminUser, State(s): State<AppState>, Query(q): Query<UploadQ>, body: Bytes) -> ApiResult<(StatusCode, Json<Value>)> {
    if body.is_empty() || body.len() > MAX_ASSET {
        return Err(bad(format!("Bild zu groß (max. {} MB)", MAX_ASSET / 1024 / 1024)));
    }
    // Kein SVG: könnte Skripte enthalten. Nur Rasterbilder.
    let ct = match crate::branding::sniff_image(&body) {
        Some(ct @ ("image/png" | "image/jpeg" | "image/webp")) => ct,
        _ if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") => "image/gif",
        _ => return Err(bad("Nur PNG, JPEG, WebP oder GIF erlaubt")),
    };
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM cms_assets WHERE tenant_id = $1").bind(s.tenant_id).fetch_one(&s.db).await?;
    if count >= MAX_ASSETS {
        return Err(bad(format!("Höchstens {MAX_ASSETS} Bilder – bitte alte löschen")));
    }
    let name: String = q.name.chars().filter(|c| !c.is_control()).take(120).collect();
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO cms_assets (id, tenant_id, name, content_type, data) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(&name)
        .bind(ct)
        .bind(body.to_vec())
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "cms.asset", json!({ "asset": id, "name": name })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "name": name, "url": format!("/api/cms/assets/{id}") }))))
}

async fn asset_delete(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    // Nicht löschen, solange eine Seite (Entwurf oder veröffentlicht) das Bild nutzt.
    let needle = id.to_string();
    let (used,): (i64,) = sqlx::query_as("SELECT count(*) FROM cms_pages WHERE tenant_id = $1 AND (draft::text LIKE $2 OR coalesce(published::text, '') LIKE $2)")
        .bind(s.tenant_id)
        .bind(format!("%{needle}%"))
        .fetch_one(&s.db)
        .await?;
    if used > 0 {
        return Err(ApiError::Conflict("Das Bild wird noch auf einer Seite verwendet".into()));
    }
    let r = sqlx::query("DELETE FROM cms_assets WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn asset_get(State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT content_type, data FROM cms_assets WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (ct, data) = row.ok_or(ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "public, max-age=86400, immutable".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

// ---------------------------------------------------------------- Anzeige ---

/// Menü und Login-Links: veröffentlichte Seiten, die der Besucher sehen darf.
async fn nav(State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let logged_in = user_from_headers(&s, &headers).await.is_ok();
    let rows: Vec<(String, String, String, bool, bool, String)> = sqlx::query_as(
        "SELECT slug, title, icon, in_menu, on_login, visibility FROM cms_pages
         WHERE tenant_id = $1 AND published IS NOT NULL AND (in_menu OR on_login) AND ($2 OR visibility = 'public') ORDER BY sort, title",
    )
    .bind(s.tenant_id)
    .bind(logged_in)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(slug, title, icon, in_menu, on_login, visibility)| json!({ "slug": slug, "title": title, "icon": icon, "in_menu": in_menu, "on_login": on_login, "public": visibility == "public" }))
        .collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct PageQ {
    #[serde(default)]
    preview: Option<String>,
}

/// Eine Seite anzeigen. Kundenseiten nur angemeldet; Vorschau (Entwurf) nur für Admins.
async fn page(State(s): State<AppState>, headers: HeaderMap, Path(slug): Path<String>, Query(q): Query<PageQ>) -> ApiResult<Json<Value>> {
    let user = user_from_headers(&s, &headers).await.ok();
    let row: Option<PageRow> = sqlx::query_as(&format!("SELECT {PAGE_COLS} FROM cms_pages WHERE tenant_id = $1 AND slug = $2")).bind(s.tenant_id).bind(&slug).fetch_optional(&s.db).await?;
    let p = row.ok_or(ApiError::NotFound)?;
    let preview = matches!(q.preview.as_deref(), Some("1" | "true")) && user.as_ref().is_some_and(|u| u.is_admin);
    let blocks = if preview { Some(p.draft.clone()) } else { p.published.clone() };
    let blocks = blocks.ok_or(ApiError::NotFound)?;
    if p.visibility != "public" && user.is_none() {
        return Err(ApiError::Unauthorized);
    }
    Ok(Json(json!({ "slug": p.slug, "title": p.title, "icon": p.icon, "public": p.visibility == "public", "preview": preview, "blocks": render(&blocks) })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_videos() {
        assert!(url_ok("https://discord.gg/x") && url_ok("/seite/regeln") && url_ok("mailto:a@b.de") && url_ok(""));
        assert!(!url_ok("javascript:alert(1)") && !url_ok("//evil.com") && !url_ok("data:text/html,x") && !url_ok("https://a b"));
        assert_eq!(video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), Some(("youtube", "dQw4w9WgXcQ".into())));
        assert_eq!(video_id("https://youtu.be/dQw4w9WgXcQ?t=3"), Some(("youtube", "dQw4w9WgXcQ".into())));
        assert_eq!(video_id("https://vimeo.com/123456"), Some(("vimeo", "123456".into())));
        assert_eq!(video_id("https://evil.com/watch?v=x"), None);
        assert_eq!(video_id("http://youtube.com/watch?v=x"), None);
    }

    #[test]
    fn blocks_are_checked() {
        let a = Uuid::now_v7();
        let ok = validate_blocks(vec![Block::Hero { title: "Hi".into(), text: String::new(), button_label: String::new(), button_url: "/".into(), image: Some(a), align: "x".into() }], &[a]).unwrap();
        assert!(matches!(&ok[0], Block::Hero { align, .. } if align == "center"));
        assert!(validate_blocks(vec![Block::Button { label: "x".into(), url: "javascript:alert(1)".into(), style: String::new() }], &[]).is_err());
        assert!(validate_blocks(vec![Block::Image { asset: Uuid::now_v7(), alt: String::new(), caption: String::new(), width: String::new() }], &[]).is_err(), "fremdes Bild");
        let b: Block = serde_json::from_value(json!({ "type": "html", "html": "<script>" })).unwrap_or(Block::Divider {});
        assert_eq!(b, Block::Divider {}, "unbekannte Bausteine werden nicht angenommen");
        assert!(serde_json::from_value::<Block>(json!({ "type": "prices", "title": "", "items": [] })).is_err(), "kein Preis-/Bestell-Baustein");
        let old = json!([{ "type": "prices", "items": [] }, { "type": "divider" }]);
        assert_eq!(render(&old), json!([{ "type": "divider" }]), "alte Preis-Bausteine werden ausgeblendet");
    }
}
