//! Steam Workshop: Kunden fügen Mods per Link, ID oder ganze Sammlungen hinzu – für jedes Gem,
//! das einen Workshop angibt (`workshop` im Gem). Zwei Arten:
//! - `steamcmd`: Der Node lädt die Mods per SteamCMD in den Serverordner (z. B. Arma 3, DayZ).
//! - `server`: Das Spiel lädt selbst (z. B. ARK, Garry's Mod) – das Panel pflegt nur die Liste.
//!
//! In beiden Fällen kann das Gem eine Variable angeben, in die das Panel die Mod-Liste schreibt
//! (z. B. `MODS=@cba_a3;@ace`). Titel, Größe und Zugehörigkeit zum Spiel prüft das Panel über die
//! öffentliche Steam-API (ohne Schlüssel). Die Suche im Workshop braucht einen Steam-Web-API-
//! Schlüssel des Hosters (kostenlos, optional).

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    routes::{addons::http, servers::{load_perm, ServerRow}, validate_variables},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use nexo_common::template::{workshop_slug, Template, WorkshopCfg};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::Duration,
};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/workshop", get(overview).post(add))
        .route("/api/servers/{id}/workshop/search", get(search))
        .route("/api/servers/{id}/workshop/update", post(update_all))
        .route("/api/servers/{id}/workshop/order", post(reorder))
        .route("/api/servers/{id}/workshop/{wid}", delete(remove))
        .route("/api/admin/workshop", get(get_settings).put(put_settings))
}

const SOURCE: &str = "workshop";
const STEAM: &str = "https://api.steampowered.com";
/// Höchstzahl Workshop-Inhalte je Server (Sammlungen können sehr groß sein).
const MAX_ITEMS: usize = 200;
/// Längste Laufzeit eines Ladevorgangs (der Node bricht nach 60 Minuten selbst ab).
const JOB_TIMEOUT: Duration = Duration::from_secs(65 * 60);

/// Laufende/letzte Ladevorgänge je Server (nur im Speicher – nach einem Panel-Neustart neu starten).
#[derive(Clone)]
struct Job {
    running: bool,
    started: chrono::DateTime<chrono::Utc>,
    count: usize,
    message: String,
    failed: Vec<String>,
}
static JOBS: std::sync::LazyLock<Mutex<HashMap<Uuid, Job>>> = std::sync::LazyLock::new(Default::default);

/// Details eines Workshop-Inhalts aus der Steam-API.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub title: String,
    pub app_id: u64,
    pub bytes: u64,
    pub updated: i64,
}

fn as_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Workshop-IDs aus Eingabe lesen: Zahlen oder Links (`…/filedetails/?id=123`), mehrere getrennt
/// durch Leerzeichen, Komma, Semikolon oder Zeilenumbruch.
pub fn parse_ids(input: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for part in input.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let id = if let Some(pos) = p.find("id=") {
            p[pos + 3..].chars().take_while(char::is_ascii_digit).collect::<String>()
        } else {
            p.chars().filter(char::is_ascii_digit).collect()
        };
        if let Ok(n) = id.parse::<u64>() {
            if n > 0 && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

async fn steam_post(path: &str, form: &[(String, String)]) -> ApiResult<Value> {
    let resp = http()
        .post(format!("{STEAM}{path}"))
        .form(form)
        .send()
        .await
        .map_err(|e| ApiError::Node(format!("Steam nicht erreichbar: {e}")))?;
    if !resp.status().is_success() {
        return Err(ApiError::Node(format!("Steam antwortet {}", resp.status())));
    }
    resp.json().await.map_err(|e| ApiError::Node(format!("Steam: {e}")))
}

/// Sammlungen in ihre Inhalte auflösen (eine Ebene tief, verschachtelte Sammlungen ebenfalls).
async fn expand_collections(ids: &[u64]) -> ApiResult<Vec<u64>> {
    let mut form = vec![("collectioncount".to_string(), ids.len().to_string())];
    for (i, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{i}]"), id.to_string()));
    }
    let v = steam_post("/ISteamRemoteStorage/GetCollectionDetails/v1/", &form).await?;
    let mut out = Vec::new();
    let details = v["response"]["collectiondetails"].as_array().cloned().unwrap_or_default();
    for (i, id) in ids.iter().enumerate() {
        let d = details.iter().find(|d| d["publishedfileid"].as_str().and_then(|s| s.parse().ok()) == Some(*id)).or_else(|| details.get(i));
        let children: Vec<u64> = d
            .filter(|d| d["result"].as_i64() == Some(1))
            .and_then(|d| d["children"].as_array())
            .map(|c| c.iter().filter_map(|c| as_u64(&c["publishedfileid"])).collect())
            .unwrap_or_default();
        if children.is_empty() {
            out.push(*id);
        } else {
            for c in children {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
    }
    Ok(out)
}

pub async fn details(ids: &[u64]) -> ApiResult<Vec<Item>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(100) {
        let mut form = vec![("itemcount".to_string(), chunk.len().to_string())];
        for (i, id) in chunk.iter().enumerate() {
            form.push((format!("publishedfileids[{i}]"), id.to_string()));
        }
        let v = steam_post("/ISteamRemoteStorage/GetPublishedFileDetails/v1/", &form).await?;
        for d in v["response"]["publishedfiledetails"].as_array().cloned().unwrap_or_default() {
            if d["result"].as_i64() != Some(1) {
                continue;
            }
            let Some(id) = as_u64(&d["publishedfileid"]) else { continue };
            out.push(Item {
                id,
                title: d["title"].as_str().unwrap_or_default().chars().take(200).collect(),
                app_id: as_u64(&d["consumer_app_id"]).or_else(|| as_u64(&d["creator_app_id"])).unwrap_or(0),
                bytes: as_u64(&d["file_size"]).unwrap_or(0),
                updated: d["time_updated"].as_i64().unwrap_or(0),
            });
        }
    }
    Ok(out)
}

/// Gehört ein Workshop-Inhalt zum Spiel des Gems? Manche Spiele haben eine eigene App-ID für
/// den Server (z. B. Arma 3 Server 233780, Workshop 107410) – maßgeblich ist die des Gems.
fn belongs(item: &Item, cfg: &WorkshopCfg) -> bool {
    item.app_id == cfg.app_id as u64
}

async fn cfg_of(s: &AppState, row: &ServerRow) -> ApiResult<(Template, WorkshopCfg)> {
    let tid = row.template_id.ok_or_else(|| bad("Server hat kein Gem"))?;
    let (data,): (Value,) = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_one(&s.db).await?;
    let t: Template = serde_json::from_value(data).map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    let cfg = t.workshop.clone().ok_or_else(|| bad("Für dieses Spiel gibt es keinen Steam Workshop"))?;
    Ok((t, cfg))
}

/// Gespeicherte Workshop-Inhalte: (Zeilen-ID, Workshop-ID, Name, Ordnername, Zielordner, Stand)
type Rec = (Uuid, String, String, String, String, String);

async fn records(s: &AppState, server: Uuid) -> ApiResult<Vec<Rec>> {
    Ok(sqlx::query_as("SELECT id, project_id, name, filename, folder, version_id FROM server_addons WHERE server_id = $1 AND source = $2 ORDER BY installed_at, name")
        .bind(server)
        .bind(SOURCE)
        .fetch_all(&s.db)
        .await?)
}

/// Ordnername eines Mods (bei Spielen mit Kleinschreibung gleich klein, passend zum Ordner).
fn slug_for(cfg: &WorkshopCfg, it: &Item) -> String {
    let s = workshop_slug(&it.title, it.id);
    if cfg.lowercase { s.to_lowercase() } else { s }
}

/// Zielordner eines Mods (nur `steamcmd`).
fn target(cfg: &WorkshopCfg, id: u64, slug: &str) -> String {
    let t = WorkshopCfg::fill(&cfg.target, id, slug);
    if cfg.lowercase { t.to_lowercase() } else { t }
}

async fn record(s: &AppState, server: Uuid, it: &Item, slug: &str, folder: &str) -> ApiResult<()> {
    // Reihenfolge (installed_at) bleibt beim Aktualisieren erhalten – sie ist die Ladereihenfolge.
    sqlx::query(
        "INSERT INTO server_addons (id, server_id, source, project_id, name, version_id, version_name, filename, folder, loader, game_version)
         VALUES ($1, $2, $3, $4, $5, $6, $6, $7, $8, '', $9)
         ON CONFLICT (server_id, source, project_id) DO UPDATE SET name = $5, version_id = $6, version_name = $6, filename = $7, folder = $8",
    )
    .bind(Uuid::now_v7())
    .bind(server)
    .bind(SOURCE)
    .bind(it.id.to_string())
    .bind(&it.title)
    .bind(it.updated.to_string())
    .bind(slug)
    .bind(folder)
    .bind(it.app_id.to_string())
    .execute(&s.db)
    .await?;
    Ok(())
}

/// Mod-Liste in die Variable des Gems schreiben (wenn es eine angibt).
async fn sync_variable(s: &AppState, server: Uuid) -> ApiResult<()> {
    let row: ServerRow = sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(server).fetch_one(&s.db).await?;
    let (t, cfg) = cfg_of(s, &row).await?;
    if cfg.variable.is_empty() {
        return Ok(());
    }
    let mods: Vec<(u64, String)> = records(s, server).await?.into_iter().filter_map(|r| Some((r.1.parse().ok()?, r.3))).collect();
    let value = cfg.variable_value(&mods);
    let mut env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    if env.get(&cfg.variable) == Some(&value) {
        return Ok(());
    }
    env.insert(cfg.variable.clone(), value);
    let env = validate_variables(&t, &env, true)?;
    s.node(row.node_id).await?.patch(&format!("/api/servers/{server}"), &json!({ "env": env })).await?;
    sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(server).bind(json!(env)).execute(&s.db).await?;
    Ok(())
}

fn job_of(id: Uuid) -> Option<Job> {
    JOBS.lock().unwrap().get(&id).cloned()
}

/// Startet das Laden auf dem Node im Hintergrund (der Kunde sieht den Fortschritt in der Konsole).
async fn start_download(s: &AppState, row: &ServerRow, cfg: &WorkshopCfg, items: Vec<(Item, String, String)>, user: Uuid) -> ApiResult<()> {
    {
        let mut jobs = JOBS.lock().unwrap();
        if jobs.get(&row.id).is_some_and(|j| j.running) {
            return Err(ApiError::Conflict("Es lädt schon – bitte warten, bis der Workshop fertig ist".into()));
        }
        jobs.insert(row.id, Job { running: true, started: chrono::Utc::now(), count: items.len(), message: String::new(), failed: vec![] });
    }
    let node = s.node(row.node_id).await?;
    let live: Value = node.get(&format!("/api/servers/{}", row.id)).await.unwrap_or(Value::Null);
    if live["state"] != "offline" {
        JOBS.lock().unwrap().remove(&row.id);
        return Err(ApiError::Conflict("Bitte den Server zuerst stoppen – Workshop-Mods werden bei gestopptem Server geladen".into()));
    }
    let body = json!({
        "app_id": cfg.app_id, "login": cfg.login, "lowercase": cfg.lowercase, "keys_dir": cfg.keys_dir,
        "bytes": items.iter().map(|(i, _, _)| i.bytes).sum::<u64>(),
        "items": items.iter().map(|(i, _, t)| json!({ "id": i.id, "target": t })).collect::<Vec<_>>(),
    });
    let (s, sid) = (s.clone(), row.id);
    tokio::spawn(async move {
        let res = node.post_timeout(&format!("/api/servers/{sid}/workshop"), &body, JOB_TIMEOUT).await;
        let mut failed = vec![];
        let message = match res {
            Ok(v) => {
                let results: HashMap<u64, bool> = v.as_array().into_iter().flatten().filter_map(|r| Some((r["id"].as_u64()?, r["ok"].as_bool()?))).collect();
                let mut ok = 0;
                for (it, slug, tgt) in &items {
                    if results.get(&it.id).copied().unwrap_or(false) {
                        ok += 1;
                        if let Err(e) = record(&s, sid, it, slug, tgt).await {
                            tracing::warn!(server = %sid, "Workshop-Eintrag speichern: {e}");
                        }
                    } else {
                        failed.push(if it.title.is_empty() { it.id.to_string() } else { it.title.clone() });
                    }
                }
                if let Err(e) = sync_variable(&s, sid).await {
                    tracing::warn!(server = %sid, "Workshop-Variable: {e}");
                }
                s.audit(Some(user), Some(sid), "workshop.download", json!({ "ok": ok, "failed": failed.len() })).await;
                if failed.is_empty() { format!("{ok} geladen") } else { format!("{ok} geladen, {} fehlgeschlagen", failed.len()) }
            }
            Err(e) => format!("Laden fehlgeschlagen: {e}"),
        };
        if let Some(j) = JOBS.lock().unwrap().get_mut(&sid) {
            j.running = false;
            j.message = message;
            j.failed = failed;
        }
    });
    Ok(())
}

/// IDs aus einer von Hand gepflegten Variable lesen – nur wenn jeder Eintrag die reine ID ist
/// (bei `@{name}` o. Ä. lässt sich die ID nicht zurückgewinnen).
fn ids_from_variable(cfg: &WorkshopCfg, value: &str) -> Vec<u64> {
    if cfg.variable.is_empty() || cfg.entry_pattern() != "{id}" {
        return vec![];
    }
    let mut out: Vec<u64> = Vec::new();
    let sep: Vec<char> = cfg.separator().chars().collect();
    for p in value.split(|c: char| c.is_whitespace() || c == ',' || c == ';' || sep.contains(&c)).filter(|p| !p.is_empty()) {
        match p.parse::<u64>() {
            Ok(id) if id > 0 => {
                if !out.contains(&id) {
                    out.push(id)
                }
            }
            _ => return vec![], // unbekanntes Format: lieber nichts übernehmen
        }
    }
    out.truncate(MAX_ITEMS);
    out
}

/// Mods, die schon in der Variable stehen, in die Workshop-Liste übernehmen (Ladereihenfolge bleibt).
/// Bei `steamcmd` nur, wenn der Zielordner nur die ID nutzt – dort liegen sie vom Installer schon.
async fn adopt(s: &AppState, row: &ServerRow, cfg: &WorkshopCfg) -> ApiResult<bool> {
    if cfg.download == "steamcmd" && cfg.target.contains("{name}") {
        return Ok(false);
    }
    let env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    let ids = ids_from_variable(cfg, env.get(&cfg.variable).map(String::as_str).unwrap_or(""));
    if ids.is_empty() {
        return Ok(false);
    }
    let found = details(&ids).await?;
    let mut n = 0;
    let base = chrono::Utc::now() - chrono::Duration::days(1);
    for (i, wid) in ids.iter().enumerate() {
        let Some(it) = found.iter().find(|f| f.id == *wid && belongs(f, cfg)) else { continue };
        let slug = slug_for(cfg, it);
        let folder = if cfg.download == "steamcmd" { target(cfg, it.id, &slug) } else { String::new() };
        record(s, row.id, it, &slug, &folder).await?;
        sqlx::query("UPDATE server_addons SET installed_at = $3 WHERE server_id = $1 AND source = 'workshop' AND project_id = $2")
            .bind(row.id)
            .bind(wid.to_string())
            .bind(base + chrono::Duration::seconds(i as i64))
            .execute(&s.db)
            .await?;
        n += 1;
    }
    Ok(n > 0)
}

// ---------------- Kunde ----------------

async fn overview(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let tpl = match row.template_id {
        Some(tid) => sqlx::query_as::<_, (Value,)>("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?.and_then(|(d,)| serde_json::from_value::<Template>(d).ok()),
        None => None,
    };
    let Some(cfg) = tpl.and_then(|t| t.workshop) else {
        return Ok(Json(json!({ "enabled": false })));
    };
    let mut recs = records(&s, id).await?;
    if recs.is_empty() && !row.suspended {
        // Liste war bisher von Hand in der Variable gepflegt: einmalig übernehmen (Fehler egal).
        if adopt(&s, &row, &cfg).await.unwrap_or(false) {
            recs = records(&s, id).await?;
        }
    }
    let items: Vec<Value> = recs
        .into_iter()
        .map(|(rid, wid, name, _, folder, updated)| json!({ "id": rid, "workshop_id": wid, "name": name, "folder": folder, "updated": updated.parse::<i64>().ok() }))
        .collect();
    let job = job_of(id).map(|j| json!({ "running": j.running, "started": j.started, "count": j.count, "message": j.message, "failed": j.failed }));
    Ok(Json(json!({
        "enabled": true, "app_id": cfg.app_id, "mode": cfg.download, "login": cfg.login,
        "variable": cfg.variable, "search": steam_key(&s).await.is_some(),
        "items": items, "job": job, "max": MAX_ITEMS,
    })))
}

#[derive(Deserialize)]
struct AddReq {
    /// Links, IDs oder Sammlungen
    input: String,
}

async fn add(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<AddReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (_, cfg) = cfg_of(&s, &row).await?;
    let ids = parse_ids(&req.input);
    if ids.is_empty() {
        return Err(bad("Workshop-Link oder -ID eingeben, z. B. https://steamcommunity.com/sharedfiles/filedetails/?id=450814997"));
    }
    if ids.len() > MAX_ITEMS {
        return Err(bad(format!("Höchstens {MAX_ITEMS} auf einmal")));
    }
    let ids = expand_collections(&ids).await?;
    let found = details(&ids).await?;
    let (mine, foreign): (Vec<Item>, Vec<Item>) = found.into_iter().partition(|i| belongs(i, &cfg));
    let missing: Vec<u64> = ids.iter().filter(|i| !mine.iter().any(|m| m.id == **i) && !foreign.iter().any(|f| f.id == **i)).copied().collect();
    if mine.is_empty() {
        return Err(bad(if !foreign.is_empty() {
            format!("„{}“ gehört zu einem anderen Spiel", foreign[0].title)
        } else {
            "Nichts gefunden – ist der Inhalt öffentlich?".to_string()
        }));
    }
    let existing = records(&s, id).await?;
    if existing.len() + mine.iter().filter(|m| !existing.iter().any(|e| e.1 == m.id.to_string())).count() > MAX_ITEMS {
        return Err(ApiError::Conflict(format!("Höchstens {MAX_ITEMS} Workshop-Inhalte je Server")));
    }
    let skipped = json!({ "other_game": foreign.iter().map(|f| &f.title).collect::<Vec<_>>(), "not_found": missing });
    if cfg.download == "server" {
        // Das Spiel lädt selbst: nur merken und die Liste in die Variable schreiben.
        for it in &mine {
            record(&s, id, it, &slug_for(&cfg, it), "").await?;
        }
        sync_variable(&s, id).await?;
        s.audit(Some(user.id), Some(id), "workshop.add", json!({ "count": mine.len() })).await;
        return Ok((StatusCode::OK, Json(json!({ "added": mine.len(), "download": false, "skipped": skipped }))));
    }
    let items: Vec<(Item, String, String)> = mine
        .into_iter()
        .map(|it| {
            // Bereits vorhandene behalten ihren Ordner (sonst entstünden doppelte Kopien).
            let prev = existing.iter().find(|e| e.1 == it.id.to_string());
            let slug = prev.map(|p| p.3.clone()).unwrap_or_else(|| slug_for(&cfg, &it));
            let tgt = prev.map(|p| p.4.clone()).filter(|f| !f.is_empty()).unwrap_or_else(|| target(&cfg, it.id, &slug));
            (it, slug, tgt)
        })
        .collect();
    let n = items.len();
    start_download(&s, &row, &cfg, items, user.id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "added": n, "download": true, "skipped": skipped }))))
}

/// Alle Workshop-Mods neu laden (Updates der Autoren übernehmen).
async fn update_all(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (_, cfg) = cfg_of(&s, &row).await?;
    if cfg.download != "steamcmd" {
        return Err(bad("Dieses Spiel aktualisiert seine Workshop-Mods beim Start selbst"));
    }
    let recs = records(&s, id).await?;
    if recs.is_empty() {
        return Err(bad("Noch keine Workshop-Mods"));
    }
    let ids: Vec<u64> = recs.iter().filter_map(|r| r.1.parse().ok()).collect();
    let info = details(&ids).await?;
    let items: Vec<(Item, String, String)> = recs
        .into_iter()
        .filter_map(|r| {
            let wid: u64 = r.1.parse().ok()?;
            let it = info.iter().find(|i| i.id == wid).cloned().unwrap_or(Item { id: wid, title: r.2.clone(), app_id: cfg.app_id as u64, bytes: 0, updated: 0 });
            let tgt = if r.4.is_empty() { target(&cfg, wid, &r.3) } else { r.4.clone() };
            Some((it, r.3, tgt))
        })
        .collect();
    start_download(&s, &row, &cfg, items, user.id).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct OrderReq {
    /// Zeilen-IDs in gewünschter Ladereihenfolge
    ids: Vec<Uuid>,
}

/// Ladereihenfolge ändern (wichtig z. B. bei Arma: Abhängigkeiten zuerst).
async fn reorder(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<OrderReq>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let base = chrono::Utc::now() - chrono::Duration::days(1);
    for (i, rid) in req.ids.iter().take(MAX_ITEMS).enumerate() {
        sqlx::query("UPDATE server_addons SET installed_at = $3 WHERE id = $1 AND server_id = $2 AND source = 'workshop'")
            .bind(rid)
            .bind(id)
            .bind(base + chrono::Duration::seconds(i as i64))
            .execute(&s.db)
            .await?;
    }
    sync_variable(&s, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, wid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    if job_of(id).is_some_and(|j| j.running) {
        return Err(ApiError::Conflict("Es lädt gerade – bitte warten".into()));
    }
    let r: Option<(String, String)> = sqlx::query_as("SELECT name, folder FROM server_addons WHERE id = $1 AND server_id = $2 AND source = $3")
        .bind(wid)
        .bind(id)
        .bind(SOURCE)
        .fetch_optional(&s.db)
        .await?;
    let (name, folder) = r.ok_or(ApiError::NotFound)?;
    if !folder.is_empty() {
        match s.node(row.node_id).await?.post(&format!("/api/servers/{id}/files/delete"), &json!({ "path": folder })).await {
            Ok(_) | Err(ApiError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    sqlx::query("DELETE FROM server_addons WHERE id = $1").bind(wid).execute(&s.db).await?;
    sync_variable(&s, id).await?;
    s.audit(Some(user.id), Some(id), "workshop.remove", json!({ "name": name })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct SearchQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: u32,
}

/// Suche im Workshop des Spiels (braucht den Steam-Web-API-Schlüssel des Hosters).
async fn search(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<SearchQ>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    let (_, cfg) = cfg_of(&s, &row).await?;
    let key = steam_key(&s).await.ok_or_else(|| bad("Die Workshop-Suche ist nicht eingerichtet – bitte Links oder IDs einfügen"))?;
    let text = q.q.trim();
    // 12 = Textsuche, 3 = Trend (ohne Suchwort)
    let query_type = if text.is_empty() { "3" } else { "12" };
    let resp = http()
        .get(format!("{STEAM}/IPublishedFileService/QueryFiles/v1/"))
        .query(&[
            ("key", key.as_str()),
            ("appid", &cfg.app_id.to_string()),
            ("search_text", text),
            ("query_type", query_type),
            ("numperpage", "20"),
            ("page", &(q.page.max(1)).to_string()),
            ("return_details", "true"),
            ("return_previews", "false"),
            ("days", "365"),
        ])
        .send()
        .await
        .map_err(|e| ApiError::Node(format!("Steam nicht erreichbar: {e}")))?;
    if !resp.status().is_success() {
        return Err(ApiError::Node(format!("Steam antwortet {}", resp.status())));
    }
    let v: Value = resp.json().await.map_err(|e| ApiError::Node(e.to_string()))?;
    let installed: Vec<String> = records(&s, id).await?.into_iter().map(|r| r.1).collect();
    let hits: Vec<Value> = v["response"]["publishedfiledetails"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let wid = as_u64(&d["publishedfileid"])?;
            Some(json!({
                "id": wid.to_string(),
                "title": d["title"].as_str().unwrap_or_default(),
                "bytes": as_u64(&d["file_size"]).unwrap_or(0),
                "subscriptions": d["subscriptions"].as_u64().or_else(|| d["lifetime_subscriptions"].as_u64()).unwrap_or(0),
                "updated": d["time_updated"].as_i64(),
                "icon": crate::routes::addons::proxied(d["preview_url"].as_str()),
                "installed": installed.contains(&wid.to_string()),
            }))
        })
        .collect();
    Ok(Json(json!({ "total": v["response"]["total"].as_u64().unwrap_or(0), "hits": hits })))
}

// ---------------- Admin: Steam-Web-API-Schlüssel ----------------

async fn steam_key(s: &AppState) -> Option<String> {
    let row: Option<(Option<String>,)> = sqlx::query_as("SELECT steam_key_enc FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
    row.and_then(|r| r.0).and_then(|e| s.secrets.decrypt(&e).ok())
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "steam_key": steam_key(&s).await.is_some() })))
}

#[derive(Deserialize)]
struct SettingsReq {
    /// Leer = entfernen
    steam_key: String,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    let key = r.steam_key.trim();
    let enc = if key.is_empty() {
        None
    } else {
        if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad("Ein Steam-Web-API-Schlüssel hat 32 Zeichen (0–9, A–F)"));
        }
        // Schlüssel prüfen, bevor er gespeichert wird.
        let resp = http()
            .get(format!("{STEAM}/IPublishedFileService/QueryFiles/v1/"))
            .query(&[("key", key), ("appid", "4000"), ("numperpage", "1")])
            .send()
            .await
            .map_err(|e| ApiError::Node(format!("Steam nicht erreichbar: {e}")))?;
        if !resp.status().is_success() {
            return Err(bad(format!("Steam lehnt den Schlüssel ab ({})", resp.status())));
        }
        Some(s.secrets.encrypt(key)?)
    };
    sqlx::query("INSERT INTO panel_settings (tenant_id, steam_key_enc) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET steam_key_enc = $2")
        .bind(s.tenant_id)
        .bind(enc)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "settings.workshop", json!({ "steam_key": !key.is_empty() })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ids_from_links() {
        assert_eq!(parse_ids("https://steamcommunity.com/sharedfiles/filedetails/?id=450814997&searchtext="), vec![450814997]);
        assert_eq!(parse_ids("463939057, 450814997\n463939057;https://steamcommunity.com/workshop/filedetails/?id=12"), vec![463939057, 450814997, 12]);
        assert!(parse_ids("hallo").is_empty());
    }

    #[test]
    fn builds_targets_and_variable() {
        let cfg = WorkshopCfg {
            app_id: 107410, download: "steamcmd".into(), target: "@{name}".into(), lowercase: true, keys_dir: "keys".into(),
            variable: "MODS".into(), entry: "@{name}".into(), separator: ";".into(), login: true,
        };
        let slug = workshop_slug("CBA_A3", 450814997);
        assert_eq!(target(&cfg, 450814997, &slug), "@cba_a3");
        assert_eq!(cfg.variable_value(&[(450814997, "cba_a3".into()), (463939057, "ace".into())]), "@cba_a3;@ace");
        assert_eq!(workshop_slug("  ACE3 – Advanced Combat Environment ", 1), "ACE3_Advanced_Combat_Environment");
        assert_eq!(workshop_slug("★★★", 77), "77");
    }

    #[test]
    fn adopts_ids_only_from_plain_lists() {
        let mut cfg = WorkshopCfg {
            app_id: 304930, download: "server".into(), target: String::new(), lowercase: false, keys_dir: String::new(),
            variable: "WORKSHOP_IDS".into(), entry: String::new(), separator: ", ".into(), login: false,
        };
        assert_eq!(ids_from_variable(&cfg, "123, 456,123"), vec![123, 456]);
        assert_eq!(ids_from_variable(&cfg, "  "), Vec::<u64>::new());
        assert_eq!(ids_from_variable(&cfg, "123,abc"), Vec::<u64>::new());
        cfg.entry = "@{name}".into();
        assert_eq!(ids_from_variable(&cfg, "123"), Vec::<u64>::new());
    }
}
