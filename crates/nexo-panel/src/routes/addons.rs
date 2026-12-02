//! Plugin- und Mod-Installer: Modrinth, Hangar (PaperMC) und CurseForge (mit API-Schlüssel des
//! Hosters). Suche nach passender Spielversion und Loader, Installation mit Abhängigkeiten,
//! Updates, Entfernen – und Modrinth-Modpacks.
//!
//! Der Node lädt nur von freigegebenen Download-Servern und prüft die Prüfsumme.

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    routes::servers::{load_perm, ServerRow},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use nexo_common::template::Template;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Mutex, time::{Duration, Instant}};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/addons", get(installed))
        .route("/api/servers/{id}/addons/context", get(context))
        .route("/api/servers/{id}/addons/search", get(search))
        .route("/api/servers/{id}/addons/versions", get(versions))
        .route("/api/servers/{id}/addons/install", post(install))
        .route("/api/servers/{id}/addons/modpack", post(modpack).get(modpack_status))
        .route("/api/servers/{id}/addons/{aid}", axum::routing::delete(uninstall))
        .route("/api/servers/{id}/addons/{aid}/update", post(update))
        .route("/api/admin/addons", get(get_settings).put(put_settings))
        .route("/api/addon-icon", get(icon_proxy))
}

// ---------------- Symbole über das Panel laden (Datenschutz) ----------------
// Der Browser lädt Symbole nicht direkt von Modrinth/Hangar/CurseForge – sonst sähen diese die IP
// jedes Besuchers. Das Panel holt sie (nur von diesen CDNs) und hält sie kurz im Speicher.

const ICON_HOSTS: &[&str] = &["cdn.modrinth.com", "hangarcdn.papermc.io", "hangar.papermc.io", "media.forgecdn.net", "ccdn.thunderstore.io", "gcdn.thunderstore.io", "steamuserimages-a.akamaihd.net", "images.steamusercontent.com"];
const ICON_MAX: usize = 512 * 1024;

fn icon_allowed(u: &str) -> bool {
    reqwest::Url::parse(u).is_ok_and(|url| url.scheme() == "https" && url.port().is_none() && url.host_str().is_some_and(|h| ICON_HOSTS.contains(&h)))
}

/// Externe Symbol-Adresse → Panel-Adresse (unbekannte Hosts: kein Symbol).
pub(crate) fn proxied(u: Option<&str>) -> Option<String> {
    let u = u.filter(|u| icon_allowed(u))?;
    let enc: String = u.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Some(format!("/api/addon-icon?u={enc}"))
}

type IconCache = Mutex<HashMap<String, (Instant, &'static str, axum::body::Bytes)>>;
static ICONS: std::sync::LazyLock<IconCache> = std::sync::LazyLock::new(Default::default);

#[derive(Deserialize)]
struct IconQ {
    u: String,
}

async fn icon_proxy(_user: CurrentUser, Query(q): Query<IconQ>) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    if !icon_allowed(&q.u) {
        return Err(ApiError::NotFound);
    }
    let cached = ICONS.lock().unwrap().get(&q.u).filter(|c| c.0.elapsed() < Duration::from_secs(86400)).map(|c| (c.1, c.2.clone()));
    let (ct, body) = match cached {
        Some(c) => c,
        None => {
            let resp = reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(anyhow::Error::from)?
                .get(&q.u)
                .send()
                .await
                .map_err(|_| ApiError::NotFound)?;
            // Nur Rastergrafiken – SVG könnte Skripte enthalten.
            let ct: &'static str = match resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("") {
                c if c.starts_with("image/png") => "image/png",
                c if c.starts_with("image/jpeg") => "image/jpeg",
                c if c.starts_with("image/webp") => "image/webp",
                c if c.starts_with("image/gif") => "image/gif",
                _ => return Err(ApiError::NotFound),
            };
            if !resp.status().is_success() || resp.content_length().is_some_and(|l| l as usize > ICON_MAX) {
                return Err(ApiError::NotFound);
            }
            let body = resp.bytes().await.map_err(|_| ApiError::NotFound)?;
            if body.len() > ICON_MAX {
                return Err(ApiError::NotFound);
            }
            let mut c = ICONS.lock().unwrap();
            if c.len() >= 500 {
                c.retain(|_, v| v.0.elapsed() < Duration::from_secs(3600));
                if c.len() >= 500 {
                    c.clear();
                }
            }
            c.insert(q.u.clone(), (Instant::now(), ct, body.clone()));
            (ct, body)
        }
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, ct),
            (axum::http::header::CACHE_CONTROL, "private, max-age=86400"),
            (axum::http::header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ],
        body,
    )
        .into_response())
}

const PLUGIN_LOADERS: &[&str] = &["paper", "purpur", "folia", "spigot", "bukkit", "velocity", "bungeecord", "waterfall"];
const MOD_LOADERS: &[&str] = &["fabric", "forge", "neoforge", "quilt"];
/// Wie im Node: nur von hier wird geladen.
const ALLOWED_HOSTS: &[&str] = &["cdn.modrinth.com", "hangarcdn.papermc.io", "edge.forgecdn.net", "mediafilez.forgecdn.net", "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

fn folder(loader: &str) -> &'static str {
    if MOD_LOADERS.contains(&loader) { "mods" } else { "plugins" }
}

/// Loader, die dieselben Dateien laden können (Paper lädt Spigot-/Bukkit-Plugins usw.).
fn compatible_loaders(loader: &str) -> Vec<&'static str> {
    match loader {
        "paper" | "purpur" => vec!["paper", "purpur", "spigot", "bukkit"],
        "folia" => vec!["folia"],
        "spigot" | "bukkit" => vec!["spigot", "bukkit"],
        "velocity" => vec!["velocity"],
        "bungeecord" | "waterfall" => vec!["bungeecord", "waterfall"],
        "fabric" => vec!["fabric"],
        "quilt" => vec!["quilt", "fabric"],
        "forge" => vec!["forge"],
        "neoforge" => vec!["neoforge"],
        _ => vec![],
    }
}

pub(crate) fn http() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("NexoraGamePanel/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("HTTP-Client")
    })
}

/// Kurzzeit-Zwischenspeicher für Antworten der Plattformen (schont deren Limits).
static CACHE: std::sync::LazyLock<Mutex<HashMap<String, (Instant, Value)>>> = std::sync::LazyLock::new(Default::default);

pub(crate) async fn get_json(url: &str, cf_key: Option<&str>) -> ApiResult<Value> {
    if let Some((at, v)) = CACHE.lock().unwrap().get(url) {
        if at.elapsed() < Duration::from_secs(600) {
            return Ok(v.clone());
        }
    }
    let mut req = http().get(url).header("accept", "application/json");
    if let Some(k) = cf_key {
        req = req.header("x-api-key", k);
    }
    let resp = req.send().await.map_err(|e| ApiError::Node(format!("Plattform nicht erreichbar: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(if status.as_u16() == 404 { ApiError::NotFound } else { ApiError::Node(format!("Plattform antwortet {status}")) });
    }
    let v: Value = resp.json().await.map_err(|e| ApiError::Node(e.to_string()))?;
    let mut c = CACHE.lock().unwrap();
    if c.len() > 2000 {
        c.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(600));
    }
    c.insert(url.to_string(), (Instant::now(), v.clone()));
    Ok(v)
}

pub(crate) fn enc(s: &str) -> String {
    crate::s3::uri_encode(s, true)
}

async fn cf_key(s: &AppState) -> Option<String> {
    let row: Option<(Option<String>,)> = sqlx::query_as("SELECT curseforge_key_enc FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
    row.and_then(|r| r.0).and_then(|e| s.secrets.decrypt(&e).ok())
}

// ---------------- Einheitliche Darstellung ----------------

#[derive(Serialize, Clone)]
struct Hit {
    source: &'static str,
    id: String,
    name: String,
    author: String,
    description: String,
    icon: Option<String>,
    downloads: u64,
    url: String,
}

#[derive(Serialize, Clone, Debug)]
struct FileRef {
    url: Option<String>,
    filename: String,
    size: u64,
    sha1: Option<String>,
    sha256: Option<String>,
    sha512: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
struct Ver {
    id: String,
    name: String,
    date: String,
    file: Option<FileRef>,
    /// Pflicht-Abhängigkeiten (Projekt-IDs derselben Plattform)
    deps: Vec<String>,
}

fn s(v: &Value, p: &str) -> String {
    v.pointer(p).and_then(Value::as_str).unwrap_or_default().to_string()
}

// ---------------- Modrinth ----------------

async fn modrinth_search(q: &str, kind: &str, loader: &str, gv: &str, offset: u32) -> ApiResult<(Vec<Hit>, u64)> {
    let mut facets: Vec<Vec<String>> = vec![compatible_loaders(loader).iter().map(|l| format!("categories:{l}")).collect()];
    if !gv.is_empty() {
        facets.push(vec![format!("versions:{gv}")]);
    }
    facets.push(vec![format!("project_type:{}", if kind == "modpack" { "modpack" } else if MOD_LOADERS.contains(&loader) { "mod" } else { "plugin" })]);
    let url = format!(
        "https://api.modrinth.com/v2/search?query={}&limit=20&offset={offset}&index={}&facets={}",
        enc(q),
        if q.is_empty() { "downloads" } else { "relevance" },
        enc(&serde_json::to_string(&facets).unwrap_or_default())
    );
    let v = get_json(&url, None).await?;
    let hits = v["hits"].as_array().cloned().unwrap_or_default().iter().map(|h| Hit {
        source: "modrinth",
        id: s(h, "/project_id"),
        name: s(h, "/title"),
        author: s(h, "/author"),
        description: s(h, "/description"),
        icon: proxied(h["icon_url"].as_str()),
        downloads: h["downloads"].as_u64().unwrap_or(0),
        url: format!("https://modrinth.com/{}/{}", s(h, "/project_type"), s(h, "/slug")),
    }).collect();
    Ok((hits, v["total_hits"].as_u64().unwrap_or(0)))
}

async fn modrinth_versions(project: &str, loader: &str, gv: &str, kind: &str) -> ApiResult<Vec<Ver>> {
    let loaders = if kind == "modpack" { vec![loader] } else { compatible_loaders(loader) };
    let mut url = format!("https://api.modrinth.com/v2/project/{}/version?loaders={}", enc(project), enc(&serde_json::to_string(&loaders).unwrap_or_default()));
    if !gv.is_empty() {
        url.push_str(&format!("&game_versions={}", enc(&format!("[\"{gv}\"]"))));
    }
    let v = get_json(&url, None).await?;
    Ok(v.as_array().cloned().unwrap_or_default().iter().take(30).map(|x| {
        let files = x["files"].as_array().cloned().unwrap_or_default();
        let f = files.iter().find(|f| f["primary"].as_bool() == Some(true)).or_else(|| files.first());
        Ver {
            id: s(x, "/id"),
            name: format!("{} ({})", s(x, "/name"), s(x, "/version_number")),
            date: s(x, "/date_published"),
            file: f.map(|f| FileRef {
                url: f["url"].as_str().map(str::to_string),
                filename: s(f, "/filename"),
                size: f["size"].as_u64().unwrap_or(0),
                sha1: f.pointer("/hashes/sha1").and_then(Value::as_str).map(str::to_string),
                sha256: None,
                sha512: f.pointer("/hashes/sha512").and_then(Value::as_str).map(str::to_string),
            }),
            deps: x["dependencies"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["dependency_type"] == "required").filter_map(|d| d["project_id"].as_str().map(str::to_string)).collect(),
        }
    }).collect())
}

// ---------------- Hangar (PaperMC) ----------------

fn hangar_platform(loader: &str) -> Option<&'static str> {
    match loader {
        "paper" | "purpur" | "folia" | "spigot" | "bukkit" => Some("PAPER"),
        "velocity" => Some("VELOCITY"),
        "bungeecord" | "waterfall" => Some("WATERFALL"),
        _ => None,
    }
}

async fn hangar_search(q: &str, loader: &str, gv: &str, offset: u32) -> ApiResult<(Vec<Hit>, u64)> {
    let Some(platform) = hangar_platform(loader) else { return Ok((vec![], 0)) };
    let mut url = format!("https://hangar.papermc.io/api/v1/projects?limit=20&offset={offset}&platform={platform}&sort={}", if q.is_empty() { "-downloads" } else { "-stars" });
    if !q.is_empty() {
        url.push_str(&format!("&query={}", enc(q)));
    }
    if !gv.is_empty() {
        url.push_str(&format!("&version={}", enc(gv)));
    }
    let v = get_json(&url, None).await?;
    let hits = v["result"].as_array().cloned().unwrap_or_default().iter().map(|h| Hit {
        source: "hangar",
        id: s(h, "/namespace/slug"),
        name: s(h, "/name"),
        author: s(h, "/namespace/owner"),
        description: s(h, "/description"),
        icon: proxied(h["avatarUrl"].as_str()),
        downloads: h.pointer("/stats/downloads").and_then(Value::as_u64).unwrap_or(0),
        url: format!("https://hangar.papermc.io/{}/{}", s(h, "/namespace/owner"), s(h, "/namespace/slug")),
    }).collect();
    Ok((hits, v.pointer("/pagination/count").and_then(Value::as_u64).unwrap_or(0)))
}

async fn hangar_versions(project: &str, loader: &str, gv: &str) -> ApiResult<Vec<Ver>> {
    let platform = hangar_platform(loader).ok_or_else(|| bad("Hangar gibt es nur für Paper, Velocity und Waterfall"))?;
    let mut url = format!("https://hangar.papermc.io/api/v1/projects/{}/versions?limit=25&platform={platform}", enc(project));
    if !gv.is_empty() {
        url.push_str(&format!("&platformVersion={}", enc(gv)));
    }
    let v = get_json(&url, None).await?;
    Ok(v["result"].as_array().cloned().unwrap_or_default().iter().map(|x| {
        let d = x.pointer(&format!("/downloads/{platform}"));
        Ver {
            id: s(x, "/name"),
            name: s(x, "/name"),
            date: s(x, "/createdAt"),
            file: d.map(|d| FileRef {
                url: d["downloadUrl"].as_str().map(str::to_string),
                filename: d.pointer("/fileInfo/name").and_then(Value::as_str).unwrap_or_default().to_string(),
                size: d.pointer("/fileInfo/sizeBytes").and_then(Value::as_u64).unwrap_or(0),
                sha1: None,
                sha256: d.pointer("/fileInfo/sha256Hash").and_then(Value::as_str).map(str::to_string),
                sha512: None,
            }),
            deps: vec![],
        }
    }).collect())
}

// ---------------- CurseForge ----------------

fn cf_class(kind: &str, loader: &str) -> u32 {
    match kind {
        "modpack" => 4471,
        _ if MOD_LOADERS.contains(&loader) => 6,
        _ => 5,
    }
}

fn cf_loader(loader: &str) -> Option<u32> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

async fn curseforge_search(key: &str, q: &str, kind: &str, loader: &str, gv: &str, offset: u32) -> ApiResult<(Vec<Hit>, u64)> {
    let mut url = format!("https://api.curseforge.com/v1/mods/search?gameId=432&classId={}&pageSize=20&index={offset}&sortField={}&sortOrder=desc", cf_class(kind, loader), if q.is_empty() { 6 } else { 1 });
    if !q.is_empty() {
        url.push_str(&format!("&searchFilter={}", enc(q)));
    }
    if !gv.is_empty() {
        url.push_str(&format!("&gameVersion={}", enc(gv)));
    }
    if let Some(l) = cf_loader(loader) {
        url.push_str(&format!("&modLoaderType={l}"));
    }
    let v = get_json(&url, Some(key)).await?;
    let hits = v["data"].as_array().cloned().unwrap_or_default().iter().map(|h| Hit {
        source: "curseforge",
        id: h["id"].as_u64().unwrap_or(0).to_string(),
        name: s(h, "/name"),
        author: s(h, "/authors/0/name"),
        description: s(h, "/summary"),
        icon: proxied(h.pointer("/logo/thumbnailUrl").and_then(Value::as_str)),
        downloads: h["downloadCount"].as_f64().unwrap_or(0.0) as u64,
        url: s(h, "/links/websiteUrl"),
    }).collect();
    Ok((hits, v.pointer("/pagination/totalCount").and_then(Value::as_u64).unwrap_or(0)))
}

async fn curseforge_versions(key: &str, project: &str, loader: &str, gv: &str) -> ApiResult<Vec<Ver>> {
    if !project.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad("Projekt ungültig"));
    }
    let mut url = format!("https://api.curseforge.com/v1/mods/{project}/files?pageSize=25");
    if !gv.is_empty() {
        url.push_str(&format!("&gameVersion={}", enc(gv)));
    }
    if let Some(l) = cf_loader(loader) {
        url.push_str(&format!("&modLoaderType={l}"));
    }
    let v = get_json(&url, Some(key)).await?;
    Ok(v["data"].as_array().cloned().unwrap_or_default().iter().map(|x| {
        let sha1 = x["hashes"].as_array().and_then(|h| h.iter().find(|h| h["algo"] == 1)).and_then(|h| h["value"].as_str()).map(str::to_string);
        Ver {
            id: x["id"].as_u64().unwrap_or(0).to_string(),
            name: s(x, "/displayName"),
            date: s(x, "/fileDate"),
            file: Some(FileRef {
                // Fehlt die Adresse, erlaubt der Autor keine Downloads über andere Programme.
                url: x["downloadUrl"].as_str().map(str::to_string),
                filename: s(x, "/fileName"),
                size: x["fileLength"].as_u64().unwrap_or(0),
                sha1,
                sha256: None,
                sha512: None,
            }),
            deps: x["dependencies"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["relationType"] == 3).filter_map(|d| d["modId"].as_u64().map(|i| i.to_string())).collect(),
        }
    }).collect())
}

// ---------------- Kontext ----------------

#[derive(Deserialize)]
struct Ctx {
    #[serde(default)]
    loader: String,
    /// Spielversion, z. B. 1.21.4
    #[serde(default)]
    version: String,
}

fn clean_ctx(c: &Ctx) -> ApiResult<(String, String)> {
    let loader = c.loader.trim().to_lowercase();
    if !PLUGIN_LOADERS.contains(&loader.as_str()) && !MOD_LOADERS.contains(&loader.as_str()) {
        return Err(bad("Bitte die Server-Art wählen (Paper, Fabric, Forge …)"));
    }
    let gv = c.version.trim().to_string();
    if gv.len() > 20 || !gv.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(bad("Spielversion ungültig"));
    }
    Ok((loader, gv))
}

async fn template_of(s: &AppState, row: &ServerRow) -> ApiResult<Option<Template>> {
    let Some(tid) = row.template_id else { return Ok(None) };
    let d: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?;
    Ok(d.and_then(|(d,)| serde_json::from_value(d).ok()))
}

/// Server-Art aus dem Gem erraten.
fn guess_loader(t: &Template) -> &'static str {
    let hay = format!("{} {} {}", t.name, t.startup, t.variables.iter().map(|v| v.env.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
    for (needle, loader) in [("neoforge", "neoforge"), ("forge", "forge"), ("fabric", "fabric"), ("quilt", "quilt"), ("velocity", "velocity"), ("waterfall", "waterfall"), ("bungee", "bungeecord"), ("purpur", "purpur"), ("folia", "folia"), ("spigot", "spigot"), ("paper", "paper"), ("bukkit", "bukkit")] {
        if hay.contains(needle) {
            return loader;
        }
    }
    ""
}

/// Server-Art und Spielversion aus den Dateien des Servers (zuverlässiger als der Gem-Name:
/// Kunden laden z. B. selbst Fabric auf einen Vanilla-Server). Leer, wenn nichts erkennbar ist.
#[derive(Default)]
struct Detected {
    loader: Option<&'static str>,
    version: Option<String>,
    /// Ein normaler Minecraft-Server ohne Plugin-/Mod-Unterstützung.
    vanilla: bool,
}

/// Höchstens so groß wird `logs/latest.log` zum Erkennen gelesen.
const LOG_READ_MAX: u64 = 8 << 20;

fn version_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 20 && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) && v.bytes().next().is_some_and(|c| c.is_ascii_digit())
}

/// Server-Art aus den Dateinamen im Hauptordner (und Papers `version_history.json`).
/// `paper_cfg`: `config/paper-global.yml` vorhanden (neuere Paper-Versionen).
fn loader_from_files(root: &HashMap<String, bool>, history: Option<&str>, paper_cfg: bool) -> Option<&'static str> {
    let has = |n: &str| root.contains_key(n);
    let dir = |n: &str| root.get(n) == Some(&true);
    if has("velocity.toml") {
        return Some("velocity");
    }
    if has("waterfall.yml") {
        return Some("waterfall");
    }
    if dir("modules") && has("config.yml") && !has("server.properties") {
        return Some("bungeecord");
    }
    if dir(".fabric") || has("fabric-server-launch.jar") || has("fabric-server-launcher.properties") {
        return Some("fabric");
    }
    if dir(".quilt") || has("quilt-server-launch.jar") || has("quilt-server-launcher.properties") {
        return Some("quilt");
    }
    if let Some(h) = history.map(str::to_lowercase) {
        if h.contains("purpur") {
            return Some("purpur");
        }
        if h.contains("folia") {
            return Some("folia");
        }
    }
    if has("purpur.yml") {
        return Some("purpur");
    }
    if history.is_some() || paper_cfg || dir(".paper") || has("paper.yml") || has("version_history.json") {
        return Some("paper");
    }
    if has("spigot.yml") {
        return Some("spigot");
    }
    if has("bukkit.yml") {
        return Some("bukkit");
    }
    None
}

/// „Starting minecraft server version 1.21.4“ aus dem Server-Log.
fn version_from_log(log: &str) -> Option<String> {
    log.lines().take(5000).find_map(|l| {
        let i = l.find("Starting minecraft server version ")?;
        let v = l[i + 34..].split_whitespace().next()?.to_string();
        version_ok(&v).then_some(v)
    })
}

/// Papers `version_history.json`: „git-Paper-196 (MC: 1.20.1)“ → 1.20.1
fn version_from_history(h: &str) -> Option<String> {
    let i = h.find("(MC: ")?;
    let v = h[i + 5..].split(')').next()?.trim().to_string();
    version_ok(&v).then_some(v)
}

/// Forge-Bibliotheksordner „1.20.1-47.2.0“ → 1.20.1
fn version_from_forge_dir(name: &str) -> Option<String> {
    let v = name.split('-').next()?.to_string();
    (v.contains('.') && version_ok(&v)).then_some(v)
}

/// NeoForge-Version → Minecraft-Version: 21.1.77 → 1.21.1, 21.0.5 → 1.21, ab 2026: 26.1.0.3 → 26.1
fn version_from_neoforge(name: &str) -> Option<String> {
    let mut it = name.split(['.', '-']);
    let major: u32 = it.next()?.parse().ok()?;
    let minor: u32 = it.next()?.parse().ok()?;
    let v = if major >= 25 {
        format!("{major}.{minor}")
    } else if minor == 0 {
        format!("1.{major}")
    } else {
        format!("1.{major}.{minor}")
    };
    version_ok(&v).then_some(v)
}

/// Liest die Dateien des Servers und erkennt daraus Server-Art und Version.
async fn detect(s: &AppState, row: &ServerRow) -> ApiResult<Detected> {
    let id = row.id;
    let node = s.node(row.node_id).await?;
    let list = |path: &str| {
        let node = node.clone();
        let url = format!("/api/servers/{id}/files/list?path={}", enc(path));
        async move { node.get::<Vec<Value>>(&url).await.unwrap_or_default() }
    };
    let read = |path: &str| {
        let node = node.clone();
        let url = format!("/api/servers/{id}/files/contents?path={}", enc(path));
        async move { node.get_bytes(&url).await.ok().map(|b| String::from_utf8_lossy(&b).into_owned()) }
    };
    let root: HashMap<String, bool> = list("").await.iter().filter_map(|e| Some((e["name"].as_str()?.to_string(), e["is_dir"].as_bool()?))).collect();
    if root.is_empty() {
        return Ok(Detected::default());
    }
    let history = if root.contains_key("version_history.json") {
        read("version_history.json").await.and_then(|b| serde_json::from_str::<Value>(&b).ok()).and_then(|v| v["currentVersion"].as_str().map(str::to_string))
    } else {
        None
    };
    let paper_cfg = root.get("config") == Some(&true) && root.contains_key("spigot.yml") && list("config").await.iter().any(|e| e["name"] == "paper-global.yml");
    let mut d = Detected { loader: loader_from_files(&root, history.as_deref(), paper_cfg), ..Default::default() };
    // Forge/NeoForge: Bibliotheken verraten Loader und Minecraft-Version.
    if d.loader.is_none() && root.get("libraries") == Some(&true) {
        let names = |v: Vec<Value>| v.iter().filter(|e| e["is_dir"] == true).filter_map(|e| e["name"].as_str().map(str::to_string)).collect::<Vec<_>>();
        let neo = names(list("libraries/net/neoforged/neoforge").await);
        let forge = names(list("libraries/net/minecraftforge/forge").await);
        if !neo.is_empty() {
            d.loader = Some("neoforge");
            if let [one] = neo.as_slice() {
                d.version = version_from_neoforge(one);
            }
        } else if !forge.is_empty() {
            d.loader = Some("forge");
            if let [one] = forge.as_slice() {
                d.version = version_from_forge_dir(one);
            }
        }
    }
    if let Some(h) = &history {
        d.version = d.version.take().or_else(|| version_from_history(h));
    }
    // Letzter Start: gilt für alle Minecraft-Server (auch Fabric/Quilt und mehrere Forge-Versionen).
    let neo_guess = d.loader == Some("neoforge") && d.version.is_some();
    if d.version.is_none() || neo_guess {
        let small = list("logs").await.iter().any(|e| e["name"] == "latest.log" && e["size"].as_u64().is_some_and(|n| n <= LOG_READ_MAX));
        if small {
            if let Some(v) = read("logs/latest.log").await.as_deref().and_then(version_from_log) {
                d.version = Some(v);
            }
        }
    }
    d.vanilla = d.loader.is_none() && root.contains_key("server.properties");
    Ok(d)
}

async fn context(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let t = template_of(&s, &row).await?;
    // Zuerst die echten Dateien (höchstens 8 s), sonst der Gem-Name.
    let found = tokio::time::timeout(Duration::from_secs(8), detect(&s, &row)).await.ok().and_then(Result::ok).unwrap_or_default();
    let gem_loader = t.as_ref().map(guess_loader).unwrap_or("");
    let (loader, loader_from) = match found.loader {
        Some(l) => (l, "files"),
        None if !gem_loader.is_empty() => (gem_loader, "gem"),
        None => ("", ""),
    };
    // Version: feste Angabe im Gem-Feld, sonst aus den Dateien (`.mc-version` der mitgelieferten Gems zuerst).
    let env: HashMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    let mut version = ["MINECRAFT_VERSION", "MC_VERSION", "VANILLA_VERSION"].iter().find_map(|k| env.get(*k)).cloned().unwrap_or_default();
    if !version_ok(&version) {
        version = String::new();
        if let Ok(b) = s.node(row.node_id).await?.get_bytes(&format!("/api/servers/{id}/files/contents?path=.mc-version")).await {
            let v = String::from_utf8_lossy(&b).trim().to_string();
            if version_ok(&v) {
                version = v;
            }
        }
    }
    if version.is_empty() {
        version = found.version.clone().unwrap_or_default();
    }
    // Proxys (Velocity, BungeeCord, Waterfall) hängen nicht an einer Minecraft-Version.
    if matches!(loader, "velocity" | "bungeecord" | "waterfall") && found.version.is_none() && !env.keys().any(|k| k == "MINECRAFT_VERSION" || k == "MC_VERSION") {
        version = String::new();
    }
    let detected = json!({ "loader": loader_from, "version": !version.is_empty(), "vanilla": found.vanilla && loader.is_empty() });
    let mut sources = vec!["modrinth"];
    if hangar_platform(loader).is_some() || loader.is_empty() {
        sources.push("hangar");
    }
    if cf_key(&s).await.is_some() {
        sources.push("curseforge");
    }
    Ok(Json(json!({ "loader": loader, "version": version, "detected": detected, "sources": sources, "loaders": { "plugins": PLUGIN_LOADERS, "mods": MOD_LOADERS } })))
}

#[derive(Deserialize)]
struct SearchQ {
    source: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    page: u32,
    #[serde(flatten)]
    ctx: Ctx,
}

async fn search(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<SearchQ>) -> ApiResult<Json<Value>> {
    load_perm(&s, &user, id, "files").await?;
    let (loader, gv) = clean_ctx(&q.ctx)?;
    let text: String = q.q.trim().chars().take(100).collect();
    let offset = q.page.min(50) * 20;
    let (hits, total) = match q.source.as_str() {
        "modrinth" => modrinth_search(&text, &q.kind, &loader, &gv, offset).await?,
        "hangar" => hangar_search(&text, &loader, &gv, offset).await?,
        "curseforge" => curseforge_search(&cf_key(&s).await.ok_or_else(|| bad("CurseForge ist nicht eingerichtet"))?, &text, &q.kind, &loader, &gv, offset).await?,
        _ => return Err(bad("Quelle: modrinth, hangar oder curseforge")),
    };
    Ok(Json(json!({ "hits": hits, "total": total, "folder": folder(&loader) })))
}

async fn list_versions(s: &AppState, source: &str, project: &str, loader: &str, gv: &str, kind: &str) -> ApiResult<Vec<Ver>> {
    if project.is_empty() || project.len() > 100 || !project.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(bad("Projekt ungültig"));
    }
    match source {
        "modrinth" => modrinth_versions(project, loader, gv, kind).await,
        "hangar" => hangar_versions(project, loader, gv).await,
        "curseforge" => curseforge_versions(&cf_key(s).await.ok_or_else(|| bad("CurseForge ist nicht eingerichtet"))?, project, loader, gv).await,
        _ => Err(bad("Quelle unbekannt")),
    }
}

#[derive(Deserialize)]
struct VersionsQ {
    source: String,
    project: String,
    #[serde(default)]
    kind: String,
    #[serde(flatten)]
    ctx: Ctx,
}

async fn versions(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<VersionsQ>) -> ApiResult<Json<Value>> {
    load_perm(&s, &user, id, "files").await?;
    let (loader, gv) = clean_ctx(&q.ctx)?;
    Ok(Json(json!(list_versions(&s, &q.source, &q.project, &loader, &gv, &q.kind).await?)))
}

// ---------------- Installieren ----------------

fn url_allowed(u: &str) -> bool {
    reqwest::Url::parse(u).is_ok_and(|u| u.scheme() == "https" && u.port().is_none() && u.host_str().is_some_and(|h| ALLOWED_HOSTS.contains(&h)))
}

fn safe_filename(name: &str) -> Option<String> {
    let n: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._+- ()".contains(c) { c } else { '_' }).collect();
    let n = n.trim_start_matches(['.', '_', '-', '+', ' ', '(', ')']).trim_end().replace("  ", " ");
    ((5..=150).contains(&n.len()) && (n.ends_with(".jar") || n.ends_with(".zip"))).then_some(n)
}

/// Eine Version auf den Server laden. Liefert (Dateiname, Ordner).
async fn put_file(s: &AppState, row: &ServerRow, dir: &str, f: &FileRef) -> ApiResult<String> {
    let url = f.url.as_deref().ok_or_else(|| bad("Diese Datei darf nur direkt beim Anbieter heruntergeladen werden"))?;
    if !url_allowed(url) {
        return Err(bad("Download-Server nicht freigegeben"));
    }
    if f.sha1.is_none() && f.sha256.is_none() && f.sha512.is_none() {
        return Err(bad("Die Plattform liefert keine Prüfsumme – Installation abgelehnt"));
    }
    let name = safe_filename(&f.filename).ok_or_else(|| bad("Dateiname ungültig"))?;
    s.node(row.node_id)
        .await?
        .post(&format!("/api/servers/{}/files/fetch", row.id), &json!({ "url": url, "dir": dir, "filename": name, "sha1": f.sha1, "sha256": f.sha256, "sha512": f.sha512 }))
        .await?;
    Ok(name)
}

type AddonRow = (Uuid, String, String, String, String, String, String, String, String);

#[allow(clippy::too_many_arguments)]
async fn record(s: &AppState, row: &ServerRow, source: &str, project: &str, name: &str, ver: &Ver, filename: &str, dir: &str, loader: &str, gv: &str) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO server_addons (id, server_id, source, project_id, name, version_id, version_name, filename, folder, loader, game_version)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (server_id, source, project_id) DO UPDATE SET version_id = $6, version_name = $7, filename = $8, folder = $9, loader = $10, game_version = $11, installed_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(row.id)
    .bind(source)
    .bind(project)
    .bind(name)
    .bind(&ver.id)
    .bind(&ver.name)
    .bind(filename)
    .bind(dir)
    .bind(loader)
    .bind(gv)
    .execute(&s.db)
    .await?;
    Ok(())
}

async fn project_name(source: &str, project: &str, s: &AppState) -> String {
    let v = match source {
        "modrinth" => get_json(&format!("https://api.modrinth.com/v2/project/{}", enc(project)), None).await.ok().map(|v| s_(&v, "/title")),
        "curseforge" => match cf_key(s).await {
            Some(k) => get_json(&format!("https://api.curseforge.com/v1/mods/{project}"), Some(&k)).await.ok().map(|v| s_(&v, "/data/name")),
            None => None,
        },
        _ => None,
    };
    v.filter(|n| !n.is_empty()).unwrap_or_else(|| project.to_string())
}

fn s_(v: &Value, p: &str) -> String {
    s(v, p)
}

/// Installiert (oder aktualisiert) ein Projekt samt Pflicht-Abhängigkeiten.
#[allow(clippy::too_many_arguments)]
async fn install_one(s: &AppState, row: &ServerRow, source: &str, project: &str, version: Option<&str>, loader: &str, gv: &str, depth: u8, done: &mut Vec<String>) -> ApiResult<()> {
    if done.iter().any(|p| p == project) || done.len() > 30 {
        return Ok(());
    }
    done.push(project.to_string());
    let list = list_versions(s, source, project, loader, gv, "").await?;
    let ver = match version {
        Some(v) => list.into_iter().find(|x| x.id == v).ok_or_else(|| bad("Diese Version passt nicht zu deinem Server"))?,
        None => list.into_iter().find(|x| x.file.as_ref().is_some_and(|f| f.url.is_some())).ok_or_else(|| bad("Keine passende Version für deine Server-Art und Spielversion"))?,
    };
    let file = ver.file.clone().ok_or_else(|| bad("Version ohne Datei"))?;
    let dir = folder(loader);
    // Bei Updates die alte Datei ersetzen.
    let old: Option<(String, String)> = sqlx::query_as("SELECT filename, folder FROM server_addons WHERE server_id = $1 AND source = $2 AND project_id = $3")
        .bind(row.id)
        .bind(source)
        .bind(project)
        .fetch_optional(&s.db)
        .await?;
    let name = put_file(s, row, dir, &file).await?;
    if let Some((old_name, old_dir)) = old.filter(|(n, d)| n != &name || d != dir) {
        let _ = s.node(row.node_id).await?.post(&format!("/api/servers/{}/files/delete", row.id), &json!({ "path": format!("{old_dir}/{old_name}") })).await;
    }
    let pname = project_name(source, project, s).await;
    record(s, row, source, project, &pname, &ver, &name, dir, loader, gv).await?;
    if depth < 2 {
        for dep in &ver.deps {
            let installed: Option<(String,)> =
                sqlx::query_as("SELECT project_id FROM server_addons WHERE server_id = $1 AND source = $2 AND project_id = $3").bind(row.id).bind(source).bind(dep).fetch_optional(&s.db).await?;
            if installed.is_none() {
                if let Err(e) = Box::pin(install_one(s, row, source, dep, None, loader, gv, depth + 1, done)).await {
                    tracing::info!(server = %row.id, "Abhängigkeit {dep} nicht installiert: {e}");
                }
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct InstallReq {
    source: String,
    project: String,
    /// Bestimmte Version (sonst die neueste passende)
    #[serde(default)]
    version_id: Option<String>,
    #[serde(flatten)]
    ctx: Ctx,
}

async fn install(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<InstallReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (loader, gv) = clean_ctx(&r.ctx)?;
    let mut done = Vec::new();
    install_one(&s, &row, &r.source, &r.project, r.version_id.as_deref(), &loader, &gv, 0, &mut done).await?;
    s.audit(Some(user.id), Some(id), "addon.install", json!({ "source": r.source, "project": r.project, "with": done.len().saturating_sub(1) })).await;
    Ok((StatusCode::CREATED, Json(json!({ "installed": done }))))
}

async fn installed(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let rows: Vec<AddonRow> = sqlx::query_as(
        "SELECT id, source, project_id, name, version_id, version_name, filename, folder, loader || '|' || game_version FROM server_addons WHERE server_id = $1 AND source <> 'thunderstore' ORDER BY name",
    )
    .bind(row.id)
    .fetch_all(&s.db)
    .await?;
    let mut out = Vec::new();
    for (aid, source, project, name, version_id, version_name, filename, dir, ctx) in rows {
        let (loader, gv) = ctx.split_once('|').unwrap_or((ctx.as_str(), ""));
        // Neueste passende Version (zwischengespeichert) → Update verfügbar?
        let latest = list_versions(&s, &source, &project, loader, gv, "").await.ok().and_then(|l| l.into_iter().find(|v| v.file.as_ref().is_some_and(|f| f.url.is_some())));
        out.push(json!({
            "id": aid, "source": source, "project": project, "name": name, "version": version_name, "filename": filename, "folder": dir,
            "update": latest.filter(|l| l.id != version_id).map(|l| l.name),
        }));
    }
    Ok(Json(json!(out)))
}

async fn find_addon(s: &AppState, server: Uuid, aid: Uuid) -> ApiResult<AddonRow> {
    let r: Option<AddonRow> = sqlx::query_as(
        "SELECT id, source, project_id, name, version_id, version_name, filename, folder, loader || '|' || game_version FROM server_addons WHERE id = $1 AND server_id = $2",
    )
    .bind(aid)
    .bind(server)
    .fetch_optional(&s.db)
    .await?;
    r.ok_or(ApiError::NotFound)
}

async fn update(user: CurrentUser, State(s): State<AppState>, Path((id, aid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (_, source, project, ..,  ctx) = find_addon(&s, id, aid).await?;
    let (loader, gv) = ctx.split_once('|').unwrap_or((ctx.as_str(), ""));
    let mut done = Vec::new();
    install_one(&s, &row, &source, &project, None, loader, gv, 2, &mut done).await?;
    s.audit(Some(user.id), Some(id), "addon.update", json!({ "source": source, "project": project })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn uninstall(user: CurrentUser, State(s): State<AppState>, Path((id, aid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (_, source, project, name, _, _, filename, dir, _) = find_addon(&s, id, aid).await?;
    match s.node(row.node_id).await?.post(&format!("/api/servers/{id}/files/delete"), &json!({ "path": format!("{dir}/{filename}") })).await {
        Ok(_) | Err(ApiError::NotFound) | Err(ApiError::BadRequest(_)) => {}
        Err(e) => return Err(e),
    }
    sqlx::query("DELETE FROM server_addons WHERE id = $1").bind(aid).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "addon.remove", json!({ "source": source, "project": project, "name": name })).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Modpacks (Modrinth .mrpack) ----------------

#[derive(Clone, Serialize, Default)]
struct PackJob {
    state: String,
    name: String,
    done: usize,
    total: usize,
    errors: Vec<String>,
    message: String,
}

static JOBS: std::sync::LazyLock<Mutex<HashMap<Uuid, PackJob>>> = std::sync::LazyLock::new(Default::default);

#[derive(Deserialize)]
struct PackReq {
    project: String,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(flatten)]
    ctx: Ctx,
}

async fn modpack_status(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    load_perm(&s, &user, id, "files").await?;
    if let Some(j) = JOBS.lock().unwrap().get(&id).cloned() {
        return Ok(Json(json!(j)));
    }
    Ok(Json(match crate::jobs::latest(&s, "modpack", Some(id)).await {
        Some(j) => json!({ "state": j["state"], "name": j["data"]["name"], "done": 0, "total": 0, "errors": [], "message": j["error"].as_str().unwrap_or(j["step"].as_str().unwrap_or_default()) }),
        None => Value::Null,
    }))
}

async fn modpack(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<PackReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "files").await?;
    // Startparameter (Version, Loader) werden mitgesetzt → braucht auch „Einstellungen“.
    load_perm(&s, &user, id, "settings").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (loader, gv) = clean_ctx(&r.ctx)?;
    if !MOD_LOADERS.contains(&loader.as_str()) {
        return Err(bad("Modpacks gibt es für Fabric, Forge, NeoForge und Quilt"));
    }
    let live: Value = s.node(row.node_id).await?.get(&format!("/api/servers/{id}")).await?;
    if live["state"] != "offline" {
        return Err(ApiError::Conflict("Bitte den Server zuerst stoppen".into()));
    }
    if JOBS.lock().unwrap().get(&id).is_some_and(|j| j.state == "running") || crate::jobs::running(&s, "modpack", Some(id)).await {
        return Err(ApiError::Conflict("Es wird bereits ein Modpack installiert".into()));
    }
    let list = modrinth_versions(&r.project, &loader, &gv, "modpack").await?;
    let ver = match &r.version_id {
        Some(v) => list.into_iter().find(|x| &x.id == v),
        None => list.into_iter().next(),
    }
    .ok_or_else(|| bad("Keine passende Modpack-Version"))?;
    let file = ver.file.clone().ok_or_else(|| bad("Modpack ohne Datei"))?;
    let url = file.url.clone().filter(|u| url_allowed(u)).ok_or_else(|| bad("Download-Server nicht freigegeben"))?;
    JOBS.lock().unwrap().insert(id, PackJob { state: "running".into(), name: ver.name.clone(), message: "Lade Modpack …".into(), ..Default::default() });
    let job = crate::jobs::create(&s, "modpack", Some(id), "Lade Modpack …", json!({ "name": ver.name })).await?;
    let (s2, row2, uid) = (s.clone(), row.clone(), user.id);
    tokio::spawn(async move {
        let res = run_modpack(&s2, &row2, &url, &file, &loader).await;
        crate::jobs::finish(&s2, job, match &res {
            Ok(msg) => Ok(msg.as_str()),
            Err(e) => Err(e.to_string()),
        })
        .await;
        {
            let mut jobs = JOBS.lock().unwrap();
            let j = jobs.entry(row2.id).or_default();
            match res {
                Ok(msg) => {
                    j.state = "ok".into();
                    j.message = msg;
                }
                Err(e) => {
                    j.state = "failed".into();
                    j.message = e.to_string();
                }
            }
        }
        s2.audit(Some(uid), Some(row2.id), "addon.modpack", json!({ "pack": ver.name })).await;
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

fn set_job(id: Uuid, f: impl FnOnce(&mut PackJob)) {
    if let Some(j) = JOBS.lock().unwrap().get_mut(&id) {
        f(j);
    }
}

pub(crate) fn pack_path_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 300 && !p.starts_with('/') && !p.contains('\\') && !p.split('/').any(|c| c.is_empty() || c == "." || c == "..") && !p.chars().any(char::is_control)
}

async fn run_modpack(s: &AppState, row: &ServerRow, url: &str, file: &FileRef, loader: &str) -> anyhow::Result<String> {
    use sha1::Digest as _;
    let resp = http().get(url).timeout(Duration::from_secs(300)).send().await?;
    anyhow::ensure!(resp.status().is_success(), "Download {}", resp.status());
    anyhow::ensure!(resp.content_length().unwrap_or(0) <= 200 << 20, "Modpack zu groß");
    let bytes = resp.bytes().await?;
    anyhow::ensure!(bytes.len() <= 200 << 20, "Modpack zu groß");
    if let Some(want) = &file.sha512 {
        anyhow::ensure!(&hex::encode(sha2::Sha512::digest(&bytes)) == want, "Prüfsumme des Modpacks stimmt nicht");
    } else if let Some(want) = &file.sha1 {
        anyhow::ensure!(&hex::encode(sha1::Sha1::digest(&bytes)) == want, "Prüfsumme des Modpacks stimmt nicht");
    }
    type Unpacked = (Value, Vec<(String, Vec<u8>)>);
    let (index, overrides) = tokio::task::spawn_blocking(move || -> anyhow::Result<Unpacked> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let index: Value = serde_json::from_reader(zip.by_name("modrinth.index.json")?)?;
        let mut over = Vec::new();
        let mut total = 0usize;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            if f.is_dir() {
                continue;
            }
            let name = f.name().to_string();
            let rel = name.strip_prefix("server-overrides/").or_else(|| name.strip_prefix("overrides/")).map(str::to_string);
            if let Some(rel) = rel.filter(|r| pack_path_ok(r)) {
                anyhow::ensure!(f.size() <= 16 << 20, "Datei {rel} im Modpack ist zu groß");
                total += f.size() as usize;
                anyhow::ensure!(total <= 300 << 20, "Modpack-Dateien zu groß");
                let mut buf = Vec::with_capacity(f.size() as usize);
                std::io::Read::read_to_end(&mut f, &mut buf)?;
                over.push((rel, buf));
            }
        }
        Ok((index, over))
    })
    .await??;
    let files: Vec<Value> = index["files"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f.pointer("/env/server").and_then(Value::as_str) != Some("unsupported")).collect();
    set_job(row.id, |j| {
        j.total = files.len() + overrides.len();
        j.message = "Lade Mods …".into();
    });
    let node = s.node(row.node_id).await?;
    let mut errors = Vec::new();
    for f in &files {
        let path = f["path"].as_str().unwrap_or_default();
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let ok = pack_path_ok(path) && safe_filename(name).as_deref() == Some(name);
        let url = f["downloads"].as_array().and_then(|d| d.iter().filter_map(Value::as_str).find(|u| url_allowed(u)));
        let res = match (ok, url) {
            (true, Some(u)) => node
                .post(&format!("/api/servers/{}/files/fetch", row.id), &json!({ "url": u, "dir": if dir.is_empty() { "." } else { dir }, "filename": name, "sha1": f.pointer("/hashes/sha1"), "sha512": f.pointer("/hashes/sha512") }))
                .await
                .map(|_| ())
                .map_err(|e| e.to_string()),
            (false, _) => Err("Pfad ungültig".into()),
            (_, None) => Err("Download-Server nicht freigegeben".into()),
        };
        if let Err(e) = res {
            errors.push(format!("{path}: {e}"));
        }
        set_job(row.id, |j| {
            j.done += 1;
            j.errors = errors.iter().take(20).cloned().collect();
        });
    }
    set_job(row.id, |j| j.message = "Übernehme Konfiguration …".into());
    for (rel, data) in overrides {
        if let Err(e) = node.put_bytes(&format!("/api/servers/{}/files/contents?path={}", row.id, crate::s3::uri_encode(&rel, false)), data).await {
            errors.push(format!("{rel}: {e}"));
        }
        set_job(row.id, |j| {
            j.done += 1;
            j.errors = errors.iter().take(20).cloned().collect();
        });
    }
    // Spielversion und Loader-Version des Packs in die Startparameter übernehmen (wenn das Gem sie hat).
    let deps = index["dependencies"].clone();
    let mut env: HashMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    let mut set = Vec::new();
    // Die Werte stammen aus dem Pack (Dritte): nur Versionsangaben, nur in Variablen, die der Kunde
    // selbst ändern darf, und nach den Regeln des Gems geprüft.
    let tpl = crate::routes::servers::template_of(s, row).await.ok().flatten();
    let may_set = |k: &str, v: &str| {
        let version_like = !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
        version_like && tpl.as_ref().and_then(|t| t.variables.iter().find(|x| x.env == k)).is_some_and(|x| x.customer_editable())
    };
    if let Some(mc) = deps["minecraft"].as_str() {
        for k in ["MINECRAFT_VERSION", "MC_VERSION", "VANILLA_VERSION"] {
            if env.contains_key(k) && may_set(k, mc) {
                env.insert(k.into(), mc.into());
                set.push(format!("Minecraft {mc}"));
            }
        }
    }
    let loader_key = match loader {
        "fabric" => "fabric-loader",
        "quilt" => "quilt-loader",
        "forge" => "forge",
        _ => "neoforge",
    };
    if let Some(lv) = deps[loader_key].as_str() {
        for k in ["FABRIC_LOADER", "LOADER_VERSION", "FORGE_VERSION", "NEOFORGE_VERSION", "QUILT_VERSION"] {
            if env.contains_key(k) && may_set(k, lv) {
                env.insert(k.into(), lv.into());
                set.push(format!("{loader} {lv}"));
            }
        }
    }
    if !set.is_empty() {
        if let Some(t) = &tpl {
            let all: std::collections::BTreeMap<String, String> =
                env.iter().filter(|(k, _)| t.variables.iter().any(|x| &x.env == *k)).map(|(k, v)| (k.clone(), v.clone())).collect();
            crate::routes::validate_variables(t, &all, true).map_err(|e| anyhow::anyhow!("Startparameter aus dem Modpack ungültig: {e}"))?;
        }
        node.patch(&format!("/api/servers/{}", row.id), &json!({ "env": env })).await?;
        sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(row.id).bind(json!(env)).execute(&s.db).await?;
    }
    let mut msg = format!("Modpack installiert ({} Dateien).", files.len());
    if !set.is_empty() {
        msg.push_str(&format!(" Startparameter gesetzt: {}. Für eine andere Loader-Version bitte „Neu installieren“.", set.join(", ")));
    }
    if !errors.is_empty() {
        msg.push_str(&format!(" {} Dateien fehlgeschlagen.", errors.len()));
    }
    Ok(msg)
}

// ---------------- Admin ----------------

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "curseforge": cf_key(&s).await.is_some() })))
}

#[derive(Deserialize)]
struct SettingsReq {
    /// Leer = entfernen
    curseforge_key: String,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    let key = r.curseforge_key.trim();
    let enc = if key.is_empty() {
        None
    } else {
        // Schlüssel prüfen, bevor er gespeichert wird.
        let resp = http().get("https://api.curseforge.com/v1/games/432").header("x-api-key", key).send().await.map_err(|e| ApiError::Node(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(bad(format!("CurseForge lehnt den Schlüssel ab ({})", resp.status())));
        }
        Some(s.secrets.encrypt(key)?)
    };
    sqlx::query("INSERT INTO panel_settings (tenant_id, curseforge_key_enc) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET curseforge_key_enc = $2")
        .bind(s.tenant_id)
        .bind(enc)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "settings.addons", json!({ "curseforge": !key.is_empty() })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_loader_and_version() {
        let root = |names: &[(&str, bool)]| names.iter().map(|(n, d)| (n.to_string(), *d)).collect::<HashMap<_, _>>();
        let props = ("server.properties", false);
        assert_eq!(loader_from_files(&root(&[props, ("velocity.toml", false)]), None, false), Some("velocity"));
        assert_eq!(loader_from_files(&root(&[("config.yml", false), ("modules", true)]), None, false), Some("bungeecord"));
        assert_eq!(loader_from_files(&root(&[props, (".fabric", true), ("mods", true)]), None, false), Some("fabric"));
        assert_eq!(loader_from_files(&root(&[props, ("version_history.json", false)]), Some("git-Purpur-2000 (MC: 1.20.1)"), false), Some("purpur"));
        assert_eq!(loader_from_files(&root(&[props, ("version_history.json", false)]), Some("1.21.4-15-abc (MC: 1.21.4)"), false), Some("paper"));
        assert_eq!(loader_from_files(&root(&[props, ("spigot.yml", false), ("bukkit.yml", false)]), None, false), Some("spigot"));
        assert_eq!(loader_from_files(&root(&[props, ("eula.txt", false)]), None, false), None);
        assert_eq!(loader_from_files(&root(&[props, ("spigot.yml", false), (".paper", true)]), None, false), Some("paper"));
        assert_eq!(loader_from_files(&root(&[props, ("spigot.yml", false)]), None, true), Some("paper"));
        assert_eq!(version_from_history("git-Paper-196 (MC: 1.20.1)").as_deref(), Some("1.20.1"));
        assert_eq!(version_from_log("[12:00:01] [Server thread/INFO]: Starting minecraft server version 1.21.4\n").as_deref(), Some("1.21.4"));
        assert_eq!(version_from_log("nothing here"), None);
        assert_eq!(version_from_forge_dir("1.20.1-47.2.0").as_deref(), Some("1.20.1"));
        assert_eq!(version_from_neoforge("21.1.77").as_deref(), Some("1.21.1"));
        assert_eq!(version_from_neoforge("21.0.5-beta").as_deref(), Some("1.21"));
        assert_eq!(version_from_neoforge("26.1.0.3").as_deref(), Some("26.1"));
        assert!(!version_ok("latest") && !version_ok("1.21;rm") && version_ok("1.21.4"));
    }

    #[test]
    fn names_paths_hosts() {
        assert_eq!(safe_filename("LuckPerms-Bukkit 5.4.jar").as_deref(), Some("LuckPerms-Bukkit 5.4.jar"));
        assert_eq!(safe_filename("a/b.jar").as_deref(), Some("a_b.jar"));
        assert_eq!(safe_filename("../../evil.sh"), None);
        assert_eq!(safe_filename("..jar"), None);
        assert!(pack_path_ok("mods/sodium.jar") && pack_path_ok("config/a/b.toml"));
        assert!(!pack_path_ok("../x") && !pack_path_ok("/etc/x") && !pack_path_ok("a//b") && !pack_path_ok("a/./b"));
        assert!(url_allowed("https://cdn.modrinth.com/data/x/versions/y/a.jar") && !url_allowed("https://example.com/a.jar") && !url_allowed("http://cdn.modrinth.com/a.jar"));
        assert_eq!(folder("fabric"), "mods");
        assert_eq!(folder("paper"), "plugins");
        assert!(compatible_loaders("paper").contains(&"spigot"));
    }
}
