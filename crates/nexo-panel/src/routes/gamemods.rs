//! Mods für beliebige Spiele über Thunderstore (Valheim, V Rising, …). Welche Community und
//! welcher Mod-Loader zu einem Spiel gehören, steht im Gem (`mods`). Das Panel lädt die Pakete
//! selbst von Thunderstore, entpackt sie und schreibt die Dateien an die richtige Stelle
//! (bei BepInEx wie r2modman: `BepInEx/plugins/<Mod>/…`). Pflicht-Abhängigkeiten kommen mit.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    routes::{
        addons::{enc, get_json, http, pack_path_ok, proxied},
        servers::{load_perm, ServerRow},
    },
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use nexo_common::template::{package_name_ok, ModsCfg, Template};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, io::Read as _, sync::Mutex, time::Duration};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/mods", get(overview))
        .route("/api/servers/{id}/mods/search", get(search))
        .route("/api/servers/{id}/mods/install", post(install))
        .route("/api/servers/{id}/mods/{aid}/update", post(update))
        .route("/api/servers/{id}/mods/{aid}", delete(uninstall))
}

const SOURCE: &str = "thunderstore";
/// Nur von hier wird geladen (Weiterleitung von thunderstore.io auf das CDN).
const HOSTS: &[&str] = &["thunderstore.io", "ccdn.thunderstore.io", "gcdn.thunderstore.io"];
const MAX_ZIP: u64 = 200 << 20;
const MAX_TOTAL: u64 = 500 << 20;
const MAX_FILES: usize = 3000;
/// Größte Datei pro Mod (Node: bis 16 MB normal, darüber über `contents-large`).
const MAX_FILE: u64 = 256 << 20;
const NODE_SMALL: usize = 16 << 20;
/// Höchstens so viele Pakete pro Installation (Modpacks bestehen nur aus Abhängigkeiten).
const MAX_PACKAGES: usize = 80;

/// Läuft gerade eine Installation auf diesem Server? (verhindert doppelte Klicks)
static BUSY: std::sync::LazyLock<Mutex<HashSet<Uuid>>> = std::sync::LazyLock::new(Default::default);

struct BusyGuard(Uuid);
impl BusyGuard {
    fn take(id: Uuid) -> ApiResult<Self> {
        if BUSY.lock().unwrap().insert(id) { Ok(Self(id)) } else { Err(ApiError::Conflict("Es läuft bereits eine Mod-Installation – bitte kurz warten".into())) }
    }
}
impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.lock().unwrap().remove(&self.0);
    }
}

async fn cfg_of(s: &AppState, row: &ServerRow) -> ApiResult<ModsCfg> {
    let Some(tid) = row.template_id else { return Err(bad("Für dieses Spiel gibt es keine Mod-Anbindung")) };
    let d: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?;
    d.and_then(|(d,)| serde_json::from_value::<Template>(d).ok())
        .and_then(|t| t.mods)
        .filter(|m| m.validate().is_ok())
        .ok_or_else(|| bad("Für dieses Spiel gibt es keine Mod-Anbindung"))
}

// ---------------- Thunderstore ----------------

#[derive(Clone, Debug)]
struct Pkg {
    full: String,
    name: String,
    version: String,
    download: String,
    deps: Vec<String>,
}

/// `Namespace-Name-1.2.3` → `Namespace-Name`
fn strip_version(dep: &str) -> Option<String> {
    let (base, ver) = dep.rsplit_once('-')?;
    (ver.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) && package_name_ok(base)).then(|| base.to_string())
}

async fn package(full: &str) -> ApiResult<Pkg> {
    if !package_name_ok(full) {
        return Err(bad("Paketname ungültig"));
    }
    let (ns, name) = full.rsplit_once('-').unwrap();
    let v = get_json(&format!("https://thunderstore.io/api/experimental/package/{}/{}/", enc(ns), enc(name)), None).await?;
    let l = &v["latest"];
    let version = l["version_number"].as_str().unwrap_or_default().to_string();
    let download = l["download_url"].as_str().unwrap_or_default().to_string();
    if version.is_empty() || download.is_empty() {
        return Err(bad("Paket ohne Version"));
    }
    Ok(Pkg {
        full: full.to_string(),
        name: l["name"].as_str().unwrap_or(name).replace('_', " "),
        version,
        download,
        deps: l["dependencies"].as_array().map(|d| d.iter().filter_map(Value::as_str).filter_map(strip_version).collect()).unwrap_or_default(),
    })
}

fn host_ok(u: &reqwest::Url) -> bool {
    u.scheme() == "https" && u.port().is_none() && u.host_str().is_some_and(|h| HOSTS.contains(&h))
}

async fn download(url: &str) -> ApiResult<Vec<u8>> {
    let u = reqwest::Url::parse(url).map_err(|_| bad("Download-Adresse ungültig"))?;
    if !host_ok(&u) {
        return Err(bad("Download-Server nicht freigegeben"));
    }
    let resp = http().get(u).timeout(Duration::from_secs(300)).send().await.map_err(|e| ApiError::Node(format!("Thunderstore nicht erreichbar: {e}")))?;
    // Weiterleitungen nur auf Thunderstore selbst.
    if !host_ok(resp.url()) {
        return Err(bad("Download-Server nicht freigegeben"));
    }
    if !resp.status().is_success() {
        return Err(ApiError::Node(format!("Thunderstore antwortet {}", resp.status())));
    }
    if resp.content_length().unwrap_or(0) > MAX_ZIP {
        return Err(bad("Paket ist zu groß"));
    }
    let bytes = resp.bytes().await.map_err(|e| ApiError::Node(e.to_string()))?;
    if bytes.len() as u64 > MAX_ZIP {
        return Err(bad("Paket ist zu groß"));
    }
    Ok(bytes.to_vec())
}

/// Dateien im Paket, die nur zu Thunderstore gehören.
fn meta_file(p: &str) -> bool {
    !p.contains('/') && matches!(p.to_ascii_lowercase().as_str(), "manifest.json" | "icon.png" | "readme.md" | "changelog.md" | "license" | "license.md" | "license.txt")
}

/// Zielpfad einer Datei aus einem Mod-Paket (`None` = überspringen).
fn mod_target(cfg: &ModsCfg, full: &str, path: &str) -> Option<String> {
    if meta_file(path) {
        return None;
    }
    let out = if cfg.layout == "plain" {
        format!("{}/{full}/{path}", cfg.dir.trim_end_matches('/'))
    } else {
        let p = path.strip_prefix("BepInEx/").unwrap_or(path);
        let (first, rest) = p.split_once('/').unwrap_or(("", p));
        match first.to_ascii_lowercase().as_str() {
            "plugins" => format!("BepInEx/plugins/{full}/{rest}"),
            "patchers" => format!("BepInEx/patchers/{full}/{rest}"),
            "monomod" => format!("BepInEx/monomod/{full}/{rest}"),
            "config" => format!("BepInEx/config/{rest}"),
            "core" => format!("BepInEx/core/{rest}"),
            _ => format!("BepInEx/plugins/{full}/{p}"),
        }
    };
    pack_path_ok(&out).then_some(out)
}

/// Ordner, die beim Entfernen eines Mods gelöscht werden.
fn mod_dirs(cfg_layout: &str, dir: &str, full: &str) -> Vec<String> {
    if cfg_layout == "plain" {
        vec![format!("{}/{full}", dir.trim_end_matches('/'))]
    } else {
        ["plugins", "patchers", "monomod"].iter().map(|d| format!("BepInEx/{d}/{full}")).collect()
    }
}

/// Zielpfad einer Datei aus dem Loader-Paket: liegt alles in einem Ordner (z. B. `BepInExPack_Valheim/`),
/// kommt dessen Inhalt direkt in den Serverordner.
fn loader_target(top: Option<&str>, path: &str) -> Option<String> {
    if meta_file(path) {
        return None;
    }
    let p = match top {
        Some(t) => path.strip_prefix(t)?.strip_prefix('/')?,
        None => path,
    };
    pack_path_ok(p).then(|| p.to_string())
}

/// Gemeinsamer Ordner aller Nutzdateien (ohne Thunderstore-Metadateien), falls es genau einen gibt.
fn single_top(names: &[String]) -> Option<String> {
    let mut top: Option<&str> = None;
    for n in names.iter().filter(|n| !meta_file(n)) {
        let (first, _) = n.split_once('/')?;
        match top {
            None => top = Some(first),
            Some(t) if t == first => {}
            _ => return None,
        }
    }
    top.map(str::to_string)
}

struct Unpacked {
    files: Vec<(String, Vec<u8>)>,
    skipped: Vec<String>,
}

fn unpack(bytes: Vec<u8>, map: impl Fn(&str) -> Option<String>) -> anyhow::Result<Unpacked> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    anyhow::ensure!(zip.len() <= MAX_FILES, "Paket enthält zu viele Dateien");
    let (mut files, mut skipped, mut total) = (Vec::new(), Vec::new(), 0u64);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().replace('\\', "/");
        let Some(target) = map(&name) else { continue };
        if f.size() > MAX_FILE {
            skipped.push(format!("{target} (größer als 256 MB – bitte per SFTP hochladen)"));
            continue;
        }
        total += f.size();
        anyhow::ensure!(total <= MAX_TOTAL, "Paket ist entpackt zu groß");
        let mut buf = Vec::with_capacity(f.size() as usize);
        std::io::Read::read_to_end(&mut (&mut f).take(MAX_FILE + 1), &mut buf)?;
        anyhow::ensure!(buf.len() as u64 <= MAX_FILE, "Datei {target} ist zu groß");
        files.push((target, buf));
    }
    Ok(Unpacked { files, skipped })
}


fn zip_names(bytes: &[u8]) -> anyhow::Result<Vec<String>> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    Ok(zip.file_names().map(|n| n.replace('\\', "/")).collect())
}

/// Schreibt die Dateien auf den Server. Konfigurationsdateien, die es schon gibt, bleiben (Kunde hat sie evtl. angepasst).
async fn write_files(s: &AppState, row: &ServerRow, files: Vec<(String, Vec<u8>)>, errors: &mut Vec<String>) -> ApiResult<usize> {
    let node = s.node(row.node_id).await?;
    let mut n = 0;
    for (path, data) in files {
        let url = format!("/api/servers/{}/files/contents?path={}", row.id, crate::s3::uri_encode(&path, false));
        if path.starts_with("BepInEx/config/") && node.get_bytes(&url).await.is_ok() {
            continue;
        }
        let res = if data.len() > NODE_SMALL {
            let big = format!("/api/servers/{}/files/contents-large?path={}", row.id, crate::s3::uri_encode(&path, false));
            node.put_bytes(&big, data).await.map_err(|e| match e {
                ApiError::NotFound => ApiError::Node("Datei größer als 16 MB – dafür bitte den Node aktualisieren".into()),
                e => e,
            })
        } else {
            node.put_bytes(&url, data).await
        };
        match res {
            Ok(()) => n += 1,
            Err(e) => errors.push(format!("{path}: {e}")),
        }
    }
    Ok(n)
}

async fn record(s: &AppState, row: &ServerRow, p: &Pkg, folder: &str, kind: &str, community: &str) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO server_addons (id, server_id, source, project_id, name, version_id, version_name, filename, folder, loader, game_version)
         VALUES ($1, $2, $3, $4, $5, $6, $6, $4, $7, $8, $9)
         ON CONFLICT (server_id, source, project_id) DO UPDATE SET name = $5, version_id = $6, version_name = $6, folder = $7, loader = $8, game_version = $9, installed_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(row.id)
    .bind(SOURCE)
    .bind(&p.full)
    .bind(&p.name)
    .bind(&p.version)
    .bind(folder)
    .bind(kind)
    .bind(community)
    .execute(&s.db)
    .await?;
    Ok(())
}

async fn installed_version(s: &AppState, server: Uuid, full: &str) -> ApiResult<Option<String>> {
    let r: Option<(String,)> = sqlx::query_as("SELECT version_id FROM server_addons WHERE server_id = $1 AND source = $2 AND project_id = $3")
        .bind(server)
        .bind(SOURCE)
        .bind(full)
        .fetch_optional(&s.db)
        .await?;
    Ok(r.map(|r| r.0))
}

/// Mod-Loader (z. B. BepInEx) installieren bzw. aktualisieren.
async fn install_loader(s: &AppState, row: &ServerRow, cfg: &ModsCfg, errors: &mut Vec<String>) -> ApiResult<Option<String>> {
    let p = package(&cfg.loader).await?;
    if installed_version(s, row.id, &p.full).await?.as_deref() == Some(p.version.as_str()) {
        return Ok(None);
    }
    let bytes = download(&p.download).await?;
    let unpacked = tokio::task::spawn_blocking(move || -> anyhow::Result<Unpacked> {
        let top = single_top(&zip_names(&bytes)?);
        unpack(bytes, |n| loader_target(top.as_deref(), n))
    })
    .await
    .map_err(|e| ApiError::Node(e.to_string()))?
    .map_err(|e| bad(e.to_string()))?;
    errors.extend(unpacked.skipped);
    if unpacked.files.is_empty() {
        return Err(bad("Das Loader-Paket enthält keine Dateien"));
    }
    let before = errors.len();
    write_files(s, row, unpacked.files, errors).await?;
    if errors.len() > before {
        return Err(bad(format!("Mod-Loader konnte nicht vollständig eingerichtet werden: {}", errors[before..].iter().take(3).cloned().collect::<Vec<_>>().join(" · "))));
    }
    record(s, row, &p, ".", "loader", &cfg.community).await?;
    Ok(Some(format!("{} {}", p.name, p.version)))
}

/// Ein Mod samt Abhängigkeiten (Breitensuche, höchstens `MAX_PACKAGES`).
async fn install_mod(s: &AppState, row: &ServerRow, cfg: &ModsCfg, full: &str, force_update: bool, errors: &mut Vec<String>) -> ApiResult<Vec<String>> {
    let mut queue = vec![full.to_string()];
    let mut seen: HashSet<String> = HashSet::new();
    let mut done = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    while let Some(next) = queue.pop() {
        if !seen.insert(next.clone()) || next == cfg.loader {
            continue;
        }
        if seen.len() > MAX_PACKAGES {
            errors.push(format!("Mehr als {MAX_PACKAGES} Pakete – Rest übersprungen"));
            break;
        }
        let p = match package(&next).await {
            Ok(p) => p,
            Err(e) if next != full => {
                errors.push(format!("{next}: {e}"));
                continue;
            }
            Err(e) => return Err(e),
        };
        queue.extend(p.deps.iter().cloned());
        // Abhängigkeiten nur nachladen, wenn sie fehlen; das gewählte Paket immer (Neuinstallation/Update).
        let have = installed_version(s, row.id, &p.full).await?;
        if have.as_deref() == Some(p.version.as_str()) || (next != full && have.is_some() && !force_update) {
            continue;
        }
        let bytes = match download(&p.download).await {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: {e}", p.full));
                continue;
            }
        };
        let (c, f) = (cfg.clone(), p.full.clone());
        let unpacked = tokio::task::spawn_blocking(move || unpack(bytes, |n| mod_target(&c, &f, n)))
            .await
            .map_err(|e| ApiError::Node(e.to_string()))?
            .map_err(|e| bad(format!("{}: {e}", p.full)))?;
        if !unpacked.skipped.is_empty() {
            errors.extend(unpacked.skipped);
            failed.push(p.full.clone());
            continue;
        }
        // Bei Updates alte Dateien des Mods entfernen, damit nichts Veraltetes liegen bleibt.
        if have.is_some() {
            let node = s.node(row.node_id).await?;
            for d in mod_dirs(&cfg.layout, &cfg.dir, &p.full) {
                let _ = node.post(&format!("/api/servers/{}/files/delete", row.id), &json!({ "path": d })).await;
            }
        }
        let before = errors.len();
        write_files(s, row, unpacked.files, errors).await?;
        if errors.len() > before {
            // Unvollständig – nicht als installiert führen.
            failed.push(p.full.clone());
            continue;
        }
        let folder = mod_dirs(&cfg.layout, &cfg.dir, &p.full).remove(0);
        record(s, row, &p, &folder, "mod", &cfg.community).await?;
        done.push(format!("{} {}", p.name, p.version));
    }
    if failed.iter().any(|f| f == full) {
        return Err(bad(format!("{full} konnte nicht vollständig installiert werden: {}", errors.iter().take(3).cloned().collect::<Vec<_>>().join(" · "))));
    }
    Ok(done)
}

// ---------------- Endpunkte ----------------

async fn overview(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let Ok(cfg) = cfg_of(&s, &row).await else { return Ok(Json(json!({ "enabled": false }))) };
    type Row = (Uuid, String, String, String, String);
    let rows: Vec<Row> = sqlx::query_as("SELECT id, project_id, name, version_id, loader FROM server_addons WHERE server_id = $1 AND source = $2 ORDER BY loader DESC, name")
        .bind(id)
        .bind(SOURCE)
        .fetch_all(&s.db)
        .await?;
    let mut out = Vec::new();
    for (aid, full, name, version, kind) in rows {
        let latest = package(&full).await.ok().map(|p| p.version);
        out.push(json!({ "id": aid, "package": full, "name": name, "version": version, "loader": kind == "loader", "update": latest.filter(|l| l != &version) }));
    }
    Ok(Json(json!({
        "enabled": true, "source": cfg.source, "community": cfg.community, "loader": (!cfg.loader.is_empty()).then_some(&cfg.loader),
        "layout": cfg.layout, "installed": out,
        "browse": format!("https://thunderstore.io/c/{}/", cfg.community),
    })))
}

#[derive(Deserialize)]
struct SearchQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: u32,
}

async fn search(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<SearchQ>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let cfg = cfg_of(&s, &row).await?;
    let text: String = q.q.trim().chars().take(100).collect();
    let url = format!(
        "https://thunderstore.io/api/cyberstorm/listing/{}/?q={}&ordering=most-downloaded&page={}",
        cfg.community,
        enc(&text),
        q.page.clamp(1, 50)
    );
    let v = get_json(&url, None).await?;
    let hits: Vec<Value> = v["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|h| !h["is_nsfw"].as_bool().unwrap_or(false) && !h["is_deprecated"].as_bool().unwrap_or(false))
        // Mod-Manager für den eigenen PC (r2modman) sind keine Server-Mods.
        .filter(|h| !h["name"].as_str().unwrap_or_default().to_ascii_lowercase().contains("r2modman"))
        .map(|h| {
            let (ns, name) = (h["namespace"].as_str().unwrap_or_default(), h["name"].as_str().unwrap_or_default());
            let cats: Vec<String> = h["categories"].as_array().map(|c| c.iter().filter_map(|c| c["name"].as_str().map(str::to_string)).collect()).unwrap_or_default();
            let client_only = cats.iter().any(|c| c == "Client-side") && !cats.iter().any(|c| c == "Server-side");
            json!({
                "package": format!("{ns}-{name}"), "name": name.replace('_', " "), "author": ns,
                "description": h["description"], "icon": proxied(h["icon_url"].as_str()), "downloads": h["download_count"],
                "categories": cats, "client_only": client_only, "loader": format!("{ns}-{name}") == cfg.loader,
                "url": format!("https://thunderstore.io/c/{}/p/{ns}/{name}/", cfg.community),
            })
        })
        .collect();
    Ok(Json(json!({ "hits": hits, "total": v["count"], "page": q.page.max(1) })))
}

#[derive(Deserialize)]
struct InstallReq {
    package: String,
}

async fn run(s: &AppState, row: &ServerRow, cfg: &ModsCfg, full: &str, force_update: bool) -> ApiResult<Value> {
    let _busy = BusyGuard::take(row.id)?;
    let mut errors = Vec::new();
    let loader = if cfg.loader.is_empty() { None } else { install_loader(s, row, cfg, &mut errors).await? };
    let done = if full == cfg.loader { Vec::new() } else { install_mod(s, row, cfg, full, force_update, &mut errors).await? };
    Ok(json!({ "loader": loader, "installed": done, "errors": errors.into_iter().take(30).collect::<Vec<_>>() }))
}

async fn install(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<InstallReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let cfg = cfg_of(&s, &row).await?;
    if !package_name_ok(&r.package) {
        return Err(bad("Paketname ungültig (Namespace-Name)"));
    }
    let out = run(&s, &row, &cfg, &r.package, false).await?;
    s.audit(Some(user.id), Some(id), "addon.install", json!({ "source": SOURCE, "project": r.package, "with": out["installed"].as_array().map_or(0, |a| a.len().saturating_sub(1)) })).await;
    Ok((StatusCode::CREATED, Json(out)))
}

async fn find(s: &AppState, server: Uuid, aid: Uuid) -> ApiResult<(String, String, String)> {
    let r: Option<(String, String, String)> = sqlx::query_as("SELECT project_id, name, loader FROM server_addons WHERE id = $1 AND server_id = $2 AND source = $3")
        .bind(aid)
        .bind(server)
        .bind(SOURCE)
        .fetch_optional(&s.db)
        .await?;
    r.ok_or(ApiError::NotFound)
}

async fn update(user: CurrentUser, State(s): State<AppState>, Path((id, aid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let cfg = cfg_of(&s, &row).await?;
    let (full, ..) = find(&s, id, aid).await?;
    let out = run(&s, &row, &cfg, &full, true).await?;
    s.audit(Some(user.id), Some(id), "addon.update", json!({ "source": SOURCE, "project": full })).await;
    Ok(Json(out))
}

async fn uninstall(user: CurrentUser, State(s): State<AppState>, Path((id, aid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (full, name, kind) = find(&s, id, aid).await?;
    if kind == "loader" {
        return Err(bad("Der Mod-Loader bleibt installiert. Zum vollständigen Entfernen den Server neu installieren."));
    }
    let cfg = cfg_of(&s, &row).await?;
    let node = s.node(row.node_id).await?;
    for d in mod_dirs(&cfg.layout, &cfg.dir, &full) {
        match node.post(&format!("/api/servers/{id}/files/delete"), &json!({ "path": d })).await {
            Ok(_) | Err(ApiError::NotFound) | Err(ApiError::BadRequest(_)) => {}
            Err(e) => return Err(e),
        }
    }
    sqlx::query("DELETE FROM server_addons WHERE id = $1").bind(aid).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "addon.remove", json!({ "source": SOURCE, "project": full, "name": name })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bep() -> ModsCfg {
        ModsCfg { source: "thunderstore".into(), community: "valheim".into(), loader: "denikson-BepInExPack_Valheim".into(), layout: "bepinex".into(), dir: String::new() }
    }

    #[test]
    fn maps_bepinex_like_r2modman() {
        let c = bep();
        let t = |p: &str| mod_target(&c, "Azumatt-Recycle", p);
        assert_eq!(t("plugins/Recycle.dll").as_deref(), Some("BepInEx/plugins/Azumatt-Recycle/Recycle.dll"));
        assert_eq!(t("BepInEx/plugins/sub/a.dll").as_deref(), Some("BepInEx/plugins/Azumatt-Recycle/sub/a.dll"));
        assert_eq!(t("Recycle.dll").as_deref(), Some("BepInEx/plugins/Azumatt-Recycle/Recycle.dll"));
        assert_eq!(t("config/recycle.cfg").as_deref(), Some("BepInEx/config/recycle.cfg"));
        assert_eq!(t("patchers/p.dll").as_deref(), Some("BepInEx/patchers/Azumatt-Recycle/p.dll"));
        assert_eq!(t("manifest.json"), None);
        assert_eq!(t("icon.png"), None);
        assert_eq!(t("plugins/../../etc/passwd"), None);
        let plain = ModsCfg { layout: "plain".into(), dir: "mods".into(), ..bep() };
        assert_eq!(mod_target(&plain, "a-b", "x/y.pak").as_deref(), Some("mods/a-b/x/y.pak"));
    }

    #[test]
    fn loader_is_unpacked_to_root() {
        let names: Vec<String> = ["manifest.json", "icon.png", "README.md", "BepInExPack_Valheim/", "BepInExPack_Valheim/winhttp.dll", "BepInExPack_Valheim/BepInEx/core/BepInEx.dll"]
            .iter().map(|s| s.to_string()).collect();
        let top = single_top(&names);
        assert_eq!(top.as_deref(), Some("BepInExPack_Valheim"));
        assert_eq!(loader_target(top.as_deref(), "BepInExPack_Valheim/BepInEx/core/BepInEx.dll").as_deref(), Some("BepInEx/core/BepInEx.dll"));
        assert_eq!(loader_target(top.as_deref(), "manifest.json"), None);
        assert_eq!(single_top(&["manifest.json".into(), "a/x".into(), "b/y".into()]), None);
    }

    #[test]
    fn dependency_names() {
        assert_eq!(strip_version("denikson-BepInExPack_Valheim-5.4.2202").as_deref(), Some("denikson-BepInExPack_Valheim"));
        assert_eq!(strip_version("Some-Team-Mod_Name-1.0.0").as_deref(), Some("Some-Team-Mod_Name"));
        assert_eq!(strip_version("broken"), None);
        assert!(package_name_ok("ValheimModding-Jotunn") && !package_name_ok("../x-y") && !package_name_ok("noversion"));
    }
}
