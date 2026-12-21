//! Umzug von Pterodactyl (und Pelican): Benutzer, Eggs (→ Gems), Server und ihre Dateien.
//!
//! - Application-API-Schlüssel (`ptla_…`): Benutzer, Nodes, Eggs, Server lesen.
//! - Client-API-Schlüssel eines Root-Admins (`ptlc_…`, optional): Dateien – Pterodactyl packt den
//!   Serverordner, NexoraGamePanel reicht das Archiv zum Node durch und entpackt es dort.
//!
//! Pterodactyl bleibt unverändert (bis auf das temporäre Archiv). Erneut ausführen ist sicher:
//! Bereits Übernommenes wird übersprungen. Passwörter lassen sich nicht übernehmen – Kunden bekommen
//! (falls E-Mail eingerichtet) einen Link zum Festlegen.

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    routes::admin::{self, CreateServerReq, ImportReq, UserReq},
    state::AppState,
};
use anyhow::Context;
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, sync::Mutex, time::Duration};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/migrate/inspect", post(inspect))
        .route("/api/admin/migrate/start", post(start))
        .route("/api/admin/migrate/status", get(status))
}

#[derive(Deserialize, Clone)]
struct Source {
    url: String,
    app_key: String,
    #[serde(default)]
    client_key: String,
}

struct Ptero {
    url: String,
    app: String,
    client: String,
    http: reqwest::Client,
}

impl Ptero {
    fn new(src: &Source) -> ApiResult<Self> {
        let url = src.url.trim().trim_end_matches('/').to_string();
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 200 {
            return Err(bad("Adresse des Panels: https://…"));
        }
        if src.app_key.trim().len() < 20 || src.app_key.len() > 200 || src.client_key.len() > 200 {
            return Err(bad("Application-API-Schlüssel angeben (ptla_…)"));
        }
        Ok(Self {
            url,
            app: src.app_key.trim().into(),
            client: src.client_key.trim().into(),
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).build().map_err(|e| ApiError::Internal(e.into()))?,
        })
    }

    async fn call(&self, method: reqwest::Method, path: &str, key: &str, body: Option<Value>) -> anyhow::Result<Value> {
        self.call_with(method, path, key, body, Duration::from_secs(60)).await
    }

    async fn call_with(&self, method: reqwest::Method, path: &str, key: &str, body: Option<Value>, timeout: Duration) -> anyhow::Result<Value> {
        let mut req = self.http.request(method, format!("{}{path}", self.url)).bearer_auth(key).header("accept", "Application/vnd.pterodactyl.v1+json").timeout(timeout);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let detail = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.pointer("/errors/0/detail").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
            anyhow::bail!("Pterodactyl antwortet {status} {detail}");
        }
        Ok(if text.is_empty() { Value::Null } else { serde_json::from_str(&text)? })
    }

    async fn app(&self, path: &str) -> anyhow::Result<Value> {
        self.call(reqwest::Method::GET, path, &self.app, None).await
    }

    /// Alle Seiten einer Liste.
    async fn all(&self, path: &str) -> anyhow::Result<Vec<Value>> {
        let mut out = Vec::new();
        let sep = if path.contains('?') { '&' } else { '?' };
        for page in 1..=500 {
            let v = self.app(&format!("{path}{sep}per_page=100&page={page}")).await?;
            out.extend(v["data"].as_array().cloned().unwrap_or_default().into_iter().map(|d| d["attributes"].clone()));
            let total = v.pointer("/meta/pagination/total_pages").and_then(Value::as_u64).unwrap_or(1);
            if page as u64 >= total {
                break;
            }
        }
        Ok(out)
    }
}

/// Egg aus der Application-API in das Export-Format bringen (das versteht der Gem-Import).
fn egg_to_export(e: &Value) -> Value {
    let vars: Vec<Value> = e.pointer("/relationships/variables/data").and_then(Value::as_array).cloned().unwrap_or_default().iter().map(|v| v["attributes"].clone()).collect();
    let images = match e.get("docker_images") {
        Some(Value::Object(m)) if !m.is_empty() => Value::Object(m.clone()),
        _ => json!({ "Standard": e["docker_image"] }),
    };
    json!({
        "meta": { "version": "PTDL_v2" },
        "name": e["name"], "author": e["author"], "description": e["description"],
        "docker_images": images,
        "startup": e["startup"],
        "config": {
            "files": e.pointer("/config/files").cloned().unwrap_or(json!({})),
            "startup": e.pointer("/config/startup").cloned().unwrap_or(json!({})),
            "logs": e.pointer("/config/logs").cloned().unwrap_or(json!({})),
            "stop": e.pointer("/config/stop").cloned().unwrap_or(json!("stop")),
        },
        "scripts": { "installation": { "script": e.pointer("/script/install"), "container": e.pointer("/script/container"), "entrypoint": e.pointer("/script/entry") } },
        "variables": vars,
        "file_denylist": e.pointer("/config/file_denylist").cloned().unwrap_or(json!([])),
    })
}

fn clean_username(name: &str, id: u64) -> String {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(28).collect();
    if n.len() >= 3 { n } else { format!("user{id}") }
}

// ---------------- Übersicht ----------------

async fn inspect(AdminUser(_): AdminUser, State(s): State<AppState>, Json(src): Json<Source>) -> ApiResult<Json<Value>> {
    let p = Ptero::new(&src)?;
    let fail = |e: anyhow::Error| bad(format!("{e:#}"));
    let users = p.all("/api/application/users").await.map_err(fail)?;
    let nodes = p.all("/api/application/nodes").await.map_err(fail)?;
    // Mit Egg (Spiel) – für die Anzeige und den Filter bei der Auswahl.
    let servers = p.all("/api/application/servers?include=egg").await.map_err(fail)?;
    if !p.client.is_empty() {
        p.call(reqwest::Method::GET, "/api/client/account", &p.client, None).await.map_err(|e| bad(format!("Client-API-Schlüssel: {e:#}")))?;
    }
    // Nur Server, die es hier noch gibt: gelöschte (auch im Papierkorb) lassen sich erneut übernehmen.
    let done: Vec<(String, Option<String>)> = sqlx::query_as("SELECT m.foreign_id, v.external_id FROM migration_items m JOIN servers v ON v.id = m.local_id WHERE m.tenant_id = $1 AND m.kind = 'server'")
        .bind(s.tenant_id)
        .fetch_all(&s.db)
        .await?;
    // Übernommene Server, die schon mit einem WHMCS-Dienst verknüpft sind.
    let linked: std::collections::HashSet<String> = done.iter().filter(|d| d.1.as_deref().is_some_and(|e| e.starts_with("whmcs-service-"))).map(|d| d.0.clone()).collect();
    let done: std::collections::HashSet<String> = done.into_iter().map(|d| d.0).collect();
    let uname: HashMap<u64, String> = users.iter().map(|u| (u["id"].as_u64().unwrap_or(0), s_(u, "username"))).collect();
    let nname: HashMap<u64, String> = nodes.iter().map(|n| (n["id"].as_u64().unwrap_or(0), s_(n, "name"))).collect();
    Ok(Json(json!({
        "users": users.len(),
        "nodes": nodes.iter().map(|n| json!({ "id": n["id"], "name": n["name"], "fqdn": n["fqdn"] })).collect::<Vec<_>>(),
        "servers": servers.iter().map(|v| json!({
            "id": v["id"], "uuid": v["uuid"], "identifier": v["identifier"], "name": v["name"],
            "owner": uname.get(&v["user"].as_u64().unwrap_or(0)), "node_id": v["node"], "node": nname.get(&v["node"].as_u64().unwrap_or(0)),
            "game": v.pointer("/relationships/egg/attributes/name").and_then(Value::as_str),
            "memory_mb": v.pointer("/limits/memory"), "disk_mb": v.pointer("/limits/disk"), "suspended": v["suspended"],
            "imported": done.contains(&s_(v, "uuid")),
            "whmcs_service": whmcs_service(v),
            "whmcs_linked": linked.contains(&s_(v, "uuid")),
        })).collect::<Vec<_>>(),
        "files": !p.client.is_empty(),
        "whmcs": servers.iter().filter(|v| whmcs_service(v).is_some()).count(),
    })))
}

fn s_(v: &Value, k: &str) -> String {
    v.get(k).map(|x| match x {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }).unwrap_or_default()
}

// ---------------- Ablauf ----------------

#[derive(Clone, Serialize, Default)]
struct Job {
    state: String,
    phase: String,
    done: usize,
    total: usize,
    log: Vec<String>,
    errors: Vec<String>,
}

static JOB: std::sync::LazyLock<Mutex<Option<Job>>> = std::sync::LazyLock::new(Default::default);

fn log(msg: impl Into<String>, error: bool) {
    let msg = msg.into();
    if let Some(j) = JOB.lock().unwrap().as_mut() {
        if error {
            j.errors.push(msg.clone());
        }
        j.log.push(msg);
        if j.log.len() > 300 {
            j.log.remove(0);
        }
    }
}

fn set(f: impl FnOnce(&mut Job)) {
    if let Some(j) = JOB.lock().unwrap().as_mut() {
        f(j);
    }
}

async fn status(AdminUser(_): AdminUser, State(s): State<AppState>) -> Json<Value> {
    if let Some(j) = JOB.lock().unwrap().clone() {
        return Json(json!(j));
    }
    // Nach einem Neustart des Panels: Stand aus der Datenbank.
    Json(match crate::jobs::latest(&s, "migrate", None).await {
        Some(j) => json!({ "state": j["state"], "phase": j["error"].as_str().unwrap_or(j["step"].as_str().unwrap_or_default()), "done": 0, "total": 0, "log": [], "errors": [] }),
        None => Value::Null,
    })
}

#[derive(Deserialize)]
struct StartReq {
    #[serde(flatten)]
    source: Source,
    /// Pterodactyl-Node-ID → NexoraGamePanel-Node
    node_map: HashMap<String, Uuid>,
    /// Pterodactyl-Server-IDs (leer = alle)
    #[serde(default)]
    servers: Vec<u64>,
    #[serde(default = "yes")]
    copy_files: bool,
    #[serde(default = "yes")]
    send_mails: bool,
    /// WHMCS-Dienstnummer aus Pterodactyl als externe ID übernehmen (`whmcs-service-<Nr>`), damit
    /// das WHMCS-Modul von NexoraGamePanel die Server der bestehenden Dienste findet.
    #[serde(default)]
    whmcs_ids: bool,
}

/// WHMCS-Dienstnummer eines Pterodactyl-Servers: Das WHMCS-Modul von Pterodactyl trägt sie als
/// externe ID des Servers ein (nur Ziffern).
fn whmcs_service(v: &Value) -> Option<u64> {
    v["external_id"].as_str()?.trim().parse::<u64>().ok().filter(|n| *n > 0)
}

/// Externe ID für den WHMCS-Dienst, wenn sie noch frei ist. Server im Papierkorb geben sie frei.
async fn free_whmcs_id(s: &AppState, n: u64) -> anyhow::Result<Option<String>> {
    let ext = format!("whmcs-service-{n}");
    sqlx::query("UPDATE servers_all SET external_id = NULL WHERE tenant_id = $1 AND external_id = $2 AND deleted_at IS NOT NULL").bind(s.tenant_id).bind(&ext).execute(&s.db).await?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM servers WHERE tenant_id = $1 AND external_id = $2)").bind(s.tenant_id).bind(&ext).fetch_one(&s.db).await?;
    if taken {
        log(format!("WHMCS-Dienst {n}: Im Panel gibt es schon einen Server mit dieser Dienstnummer – nicht verknüpft"), true);
        return Ok(None);
    }
    Ok(Some(ext))
}

fn yes() -> bool {
    true
}

async fn start(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<StartReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    if admin::is_api_key(&admin) {
        return Err(ApiError::Forbidden);
    }
    let p = Ptero::new(&r.source)?;
    if r.servers.len() > 20_000 {
        return Err(bad("Zu viele Server ausgewählt"));
    }
    if r.copy_files && p.client.is_empty() {
        return Err(bad("Zum Übernehmen der Dateien wird der Client-API-Schlüssel eines Root-Admins gebraucht"));
    }
    for nid in r.node_map.values() {
        let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE id = $1 AND tenant_id = $2").bind(nid).bind(s.tenant_id).fetch_optional(&s.db).await?;
        ok.ok_or_else(|| bad("Ziel-Node existiert nicht"))?;
    }
    if crate::jobs::running(&s, "migrate", None).await {
        return Err(ApiError::Conflict("Ein Umzug läuft bereits".into()));
    }
    *JOB.lock().unwrap() = Some(Job { state: "running".into(), phase: "Lese Pterodactyl".into(), ..Default::default() });
    let job = crate::jobs::create(&s, "migrate", None, "Lese Pterodactyl", json!({ "url": p.url })).await?;
    let s2 = s.clone();
    tokio::spawn(async move {
        let res = run(&s2, &p, &r, admin.clone()).await;
        let errors = JOB.lock().unwrap().as_ref().map(|j| j.errors.len()).unwrap_or(0);
        crate::jobs::finish(&s2, job, match &res {
            Ok(()) => Ok(if errors == 0 { "Fertig" } else { "Fertig mit Fehlern" }),
            Err(e) => Err(format!("{e:#}")),
        })
        .await;
        set(|j| {
            j.state = if res.is_ok() { "ok".into() } else { "failed".into() };
            j.phase = match &res {
                Ok(()) => "Fertig".into(),
                Err(e) => format!("Abgebrochen: {e:#}"),
            };
        });
        s2.audit(Some(admin.id), None, "migrate.pterodactyl", json!({ "url": p.url, "ok": res.is_ok() })).await;
        let done = JOB.lock().unwrap().as_ref().map(|j| (j.done, j.errors.len())).unwrap_or((0, 0));
        crate::webhooks::emit(&s2, "migration.completed", json!({ "source": "pterodactyl", "ok": res.is_ok(), "servers": done.0, "errors": done.1 })).await;
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

async fn mapped(s: &AppState, kind: &str, foreign: &str) -> Option<Uuid> {
    let r: Option<(Uuid,)> = sqlx::query_as("SELECT local_id FROM migration_items WHERE tenant_id = $1 AND kind = $2 AND foreign_id = $3")
        .bind(s.tenant_id)
        .bind(kind)
        .bind(foreign)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten();
    let id = r?.0;
    // Inzwischen gelöscht (auch nur in den Papierkorb)? Dann Vermerk verwerfen und neu übernehmen.
    let table = match kind {
        "server" => "servers",
        "user" => "users",
        "egg" => "templates",
        _ => return Some(id),
    };
    let exists: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1)")).bind(id).fetch_one(&s.db).await.unwrap_or(true);
    if exists {
        return Some(id);
    }
    let _ = sqlx::query("DELETE FROM migration_items WHERE tenant_id = $1 AND kind = $2 AND foreign_id = $3").bind(s.tenant_id).bind(kind).bind(foreign).execute(&s.db).await;
    if kind == "server" {
        // Die Kopie im Papierkorb gibt ihre Kennung frei, sonst ließe sich der Server nicht neu anlegen.
        let _ = sqlx::query("UPDATE servers_all SET external_id = NULL WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NOT NULL").bind(id).bind(s.tenant_id).execute(&s.db).await;
    }
    None
}

async fn remember(s: &AppState, kind: &str, foreign: &str, local: Uuid) {
    let _ = sqlx::query("INSERT INTO migration_items (tenant_id, kind, foreign_id, local_id) VALUES ($1, $2, $3, $4) ON CONFLICT (tenant_id, kind, foreign_id) DO UPDATE SET local_id = $4")
        .bind(s.tenant_id)
        .bind(kind)
        .bind(foreign)
        .bind(local)
        .execute(&s.db)
        .await;
}

fn api_err(e: ApiError) -> anyhow::Error {
    anyhow::anyhow!(e.to_string())
}

async fn run(s: &AppState, p: &Ptero, r: &StartReq, admin: crate::auth::CurrentUser) -> anyhow::Result<()> {
    let users = p.all("/api/application/users").await?;
    let mut servers = p.all("/api/application/servers").await?;
    if !r.servers.is_empty() {
        servers.retain(|v| v["id"].as_u64().is_some_and(|id| r.servers.contains(&id)));
    }
    servers.retain(|v| r.node_map.contains_key(&s_(v, "node")));
    set(|j| j.total = servers.len());
    let mail = r.send_mails && crate::mail::config(s).await.is_some();

    // 1. Gems aus den benutzten Eggs.
    set(|j| j.phase = "Gems".into());
    let mut eggs: Vec<(u64, u64)> = servers.iter().map(|v| (v["nest"].as_u64().unwrap_or(0), v["egg"].as_u64().unwrap_or(0))).collect();
    eggs.sort();
    eggs.dedup();
    let mut gem_of: HashMap<u64, Uuid> = HashMap::new();
    for (nest, egg) in eggs {
        let key = format!("{nest}/{egg}");
        if let Some(id) = mapped(s, "egg", &key).await {
            let exists: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM templates WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
            if exists.is_some() {
                gem_of.insert(egg, id);
                continue;
            }
        }
        match p.app(&format!("/api/application/nests/{nest}/eggs/{egg}?include=variables")).await {
            Ok(e) => {
                let data = egg_to_export(&e["attributes"]);
                let name = s_(&e["attributes"], "name");
                match admin::import_template(AdminUser(admin.clone()), State(s.clone()), Json(ImportReq { category: Some("Pterodactyl".into()), data })).await {
                    Ok((_, Json(v))) => {
                        let id: Uuid = serde_json::from_value(v["id"].clone())?;
                        remember(s, "egg", &key, id).await;
                        gem_of.insert(egg, id);
                        log(format!("Gem „{name}“ übernommen"), false);
                    }
                    Err(e) => log(format!("Egg „{name}“: {e}"), true),
                }
            }
            Err(e) => log(format!("Egg {key}: {e:#}"), true),
        }
    }

    // 2. Benutzer (nur die, denen übernommene Server gehören).
    set(|j| j.phase = "Benutzer".into());
    let needed: std::collections::HashSet<u64> = servers.iter().filter_map(|v| v["user"].as_u64()).collect();
    let mut user_of: HashMap<u64, Uuid> = HashMap::new();
    for u in users.iter().filter(|u| u["id"].as_u64().is_some_and(|id| needed.contains(&id))) {
        let pid = u["id"].as_u64().unwrap_or(0);
        let email = s_(u, "email").trim().to_lowercase();
        if let Some(id) = mapped(s, "user", &pid.to_string()).await {
            user_of.insert(pid, id);
            continue;
        }
        // Gleiche E-Mail gibt es schon → dieses Konto nehmen.
        let existing: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE tenant_id = $1 AND lower(email) = $2").bind(s.tenant_id).bind(&email).fetch_optional(&s.db).await?;
        if let Some((id,)) = existing {
            remember(s, "user", &pid.to_string(), id).await;
            user_of.insert(pid, id);
            log(format!("Benutzer {email}: vorhandenes Konto verwendet"), false);
            continue;
        }
        let mut username = clean_username(&s_(u, "username"), pid);
        for i in 0..5 {
            let (taken,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM users WHERE tenant_id = $1 AND lower(username) = lower($2))").bind(s.tenant_id).bind(&username).fetch_one(&s.db).await?;
            if !taken {
                break;
            }
            username = format!("{}{}", clean_username(&s_(u, "username"), pid).chars().take(26).collect::<String>(), pid + i);
        }
        let req = UserReq { username: username.clone(), email: email.clone(), password: None, is_admin: false, external_id: Some(format!("ptero-user:{pid}")) };
        match admin::create_user(AdminUser(admin.clone()), State(s.clone()), Json(req)).await {
            Ok((_, Json(v))) => {
                let id: Uuid = serde_json::from_value(v["id"].clone())?;
                remember(s, "user", &pid.to_string(), id).await;
                user_of.insert(pid, id);
                if mail {
                    let _ = crate::account::send_reset(s, id, &username, &email, true).await;
                }
                log(format!("Benutzer {username} angelegt{}", if mail { " (E-Mail zum Passwort-Setzen verschickt)" } else { "" }), false);
            }
            Err(e) => log(format!("Benutzer {email}: {e}"), true),
        }
    }

    // 3. Server (+ Dateien).
    let cpu_limit = crate::routes::cpu::limit(s).await.map_err(|e| anyhow::anyhow!("{e:?}"))?;
    for v in &servers {
        let name = s_(v, "name");
        let uuid = s_(v, "uuid");
        set(|j| j.phase = format!("Server „{name}“"));
        let res: anyhow::Result<()> = async {
            if let Some(local) = mapped(s, "server", &uuid).await {
                // Früher ohne WHMCS-Verknüpfung übernommen? Dann jetzt nachtragen.
                if let Some(n) = whmcs_service(v).filter(|_| r.whmcs_ids) {
                    let (cur,): (Option<String>,) = sqlx::query_as("SELECT external_id FROM servers WHERE id = $1").bind(local).fetch_one(&s.db).await?;
                    if cur.as_deref().is_none_or(|c| c.starts_with("ptero:")) {
                        if let Some(ext) = free_whmcs_id(s, n).await? {
                            sqlx::query("UPDATE servers SET external_id = $2 WHERE id = $1").bind(local).bind(&ext).execute(&s.db).await?;
                            log(format!("„{name}“ ist schon übernommen – jetzt mit WHMCS-Dienst {n} verknüpft"), false);
                            return Ok(());
                        }
                    }
                }
                log(format!("„{name}“ ist schon übernommen – übersprungen"), false);
                return Ok(());
            }
            let gem = *gem_of.get(&v["egg"].as_u64().unwrap_or(0)).ok_or_else(|| anyhow::anyhow!("Gem fehlt"))?;
            let owner = *user_of.get(&v["user"].as_u64().unwrap_or(0)).ok_or_else(|| anyhow::anyhow!("Besitzer fehlt"))?;
            let node = r.node_map[&s_(v, "node")];
            let tpl: (Value,) = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(gem).fetch_one(&s.db).await?;
            let template: nexo_common::template::Template = serde_json::from_value(tpl.0)?;
            let env_in: Map<String, Value> = v.pointer("/container/environment").and_then(Value::as_object).cloned().unwrap_or_default();
            let env: std::collections::BTreeMap<String, String> = template
                .variables
                .iter()
                .filter_map(|tv| env_in.get(&tv.env).map(|x| (tv.env.clone(), match x { Value::String(s) => s.clone(), Value::Null => String::new(), o => o.to_string() })))
                .collect();
            let image = v.pointer("/container/image").and_then(Value::as_str).filter(|i| template.images.iter().any(|t| t.image == *i)).map(str::to_string);
            let allocs = v.pointer("/relationships/allocations/data").and_then(Value::as_array).map(|a| a.len()).unwrap_or(1).max(1);
            let mem = v.pointer("/limits/memory").and_then(Value::as_i64).unwrap_or(1024);
            let whmcs = match whmcs_service(v).filter(|_| r.whmcs_ids) {
                Some(n) => free_whmcs_id(s, n).await?,
                None => None,
            };
            let req = CreateServerReq {
                name: name.chars().take(100).collect(),
                description: s_(v, "description").chars().take(500).collect(),
                owner_id: Some(owner),
                owner_external_id: None,
                external_id: Some(whmcs.clone().unwrap_or_else(|| format!("ptero:{uuid}"))),
                template_id: gem,
                node_id: Some(node),
                image,
                memory_mb: if mem <= 0 { 4096 } else { mem.max(128) },
                cpu_percent: match v.pointer("/limits/cpu").and_then(Value::as_i64).unwrap_or(0).clamp(0, 100_000) as i32 {
                    // Ohne Limit in Pterodactyl: hier nur, wenn unbegrenzt erlaubt ist – sonst Standardwert.
                    0 if !cpu_limit.allow_unlimited => cpu_limit.default_percent,
                    c => c,
                },
                disk_mb: v.pointer("/limits/disk").and_then(Value::as_i64).unwrap_or(0).max(0),
                env,
                additional_ports: (allocs as i64 - 1).clamp(0, 20),
                cpu_class: None,
                backup_limit: v.pointer("/feature_limits/backups").and_then(Value::as_i64).map(|b| b.clamp(0, 1000) as i32),
                database_limit: v.pointer("/feature_limits/databases").and_then(Value::as_i64).map(|b| b.clamp(0, 1000) as i32),
                backup_size_mb: None,
                migrated: r.copy_files,
                split_limit: None,
            };
            let (_, Json(created)) = admin::create_server(AdminUser(admin.clone()), State(s.clone()), Json(req)).await.map_err(api_err)?;
            let id: Uuid = serde_json::from_value(created["id"].clone())?;
            remember(s, "server", &uuid, id).await;
            if v["suspended"].as_bool() == Some(true) {
                sqlx::query("UPDATE servers SET suspended = true WHERE id = $1").bind(id).execute(&s.db).await?;
            }
            if r.copy_files {
                if let Err(e) = copy_files(s, p, &s_(v, "identifier"), id, node).await {
                    // Kein leerer Server, der als „übernommen“ gilt: wieder entfernen, damit ein
                    // erneuter Lauf ihn vollständig holt.
                    let _ = admin::remove_server(s, id).await;
                    let _ = sqlx::query("DELETE FROM migration_items WHERE tenant_id = $1 AND kind = 'server' AND foreign_id = $2").bind(s.tenant_id).bind(&uuid).execute(&s.db).await;
                    anyhow::bail!("Dateien nicht übernommen ({e:#}) – Server wieder entfernt, bitte erneut starten");
                }
            }
            let linked = whmcs.as_deref().map(|e| format!(", verknüpft mit {e}")).unwrap_or_default();
            log(format!("„{name}“ übernommen → neue Adresse {}{linked}", created["address"].as_str().unwrap_or("?")), false);
            Ok(())
        }
        .await;
        if let Err(e) = res {
            log(format!("„{name}“: {e:#}"), true);
        }
        set(|j| j.done += 1);
    }
    Ok(())
}

/// Dateien im Hauptordner (Name → Größe).
fn root_files(list: &Value) -> std::collections::BTreeMap<String, u64> {
    list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f.pointer("/attributes/name")?.as_str()?.to_string(), f.pointer("/attributes/size").and_then(Value::as_u64).unwrap_or(0))))
        .collect()
}

/// Von Wings beim Packen angelegtes Archiv („archive-2026-11-17T001122Z.tar.gz“).
fn is_wings_archive(name: &str) -> bool {
    name.starts_with("archive-") && name.ends_with(".tar.gz") && name.len() < 60 && name[8..].starts_with(|c: char| c.is_ascii_digit())
}

/// Auf ein neues Archiv warten, dessen Größe sich nicht mehr ändert (Wings ist fertig).
async fn wait_for_archive(p: &Ptero, base: &str, before: &std::collections::BTreeMap<String, u64>) -> anyhow::Result<String> {
    let mut last: Option<(String, u64)> = None;
    let mut stable = 0;
    for _ in 0..(6 * 360) {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let Ok(list) = p.call(reqwest::Method::GET, &format!("{base}/list?directory=%2F"), &p.client, None).await else { continue };
        let now = root_files(&list);
        let Some((name, size)) = now.into_iter().filter(|(n, _)| is_wings_archive(n) && !before.contains_key(n)).max_by(|a, b| a.0.cmp(&b.0)) else { continue };
        if last.as_ref().is_some_and(|(n, sz)| *n == name && *sz == size && size > 0) {
            stable += 1;
            if stable >= 3 {
                return Ok(name);
            }
        } else {
            stable = 0;
        }
        last = Some((name, size));
    }
    anyhow::bail!("Pterodactyl hat das Archiv nicht fertig gepackt (6 Stunden)")
}

/// Node-Aufruf bei Zeitüberschreitung/Verbindungsfehler wiederholen (bis zu 10-mal, 30 s Abstand).
async fn retry<T, F, Fut>(mut f: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    let mut last = None;
    for i in 0..10 {
        match f().await {
            Ok(v) => return Ok(v),
            Err(ApiError::Node(m)) if m.contains("Zeitüberschreitung") || m.contains("nicht erreichbar") || m.contains("Verbindungsfehler") => {
                last = Some(ApiError::Node(m));
                if i < 9 {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or(ApiError::Node("Zeitüberschreitung".into())))
}

/// Serverordner in Pterodactyl packen, Archiv zum Node durchreichen und dort entpacken.
async fn copy_files(s: &AppState, p: &Ptero, ident: &str, id: Uuid, node_id: Uuid) -> anyhow::Result<()> {
    anyhow::ensure!(ident.bytes().all(|b| b.is_ascii_alphanumeric()) && !ident.is_empty(), "Server-Kennung ungültig");
    let base = format!("/api/client/servers/{ident}/files");
    let list = p.call(reqwest::Method::GET, &format!("{base}/list?directory=%2F"), &p.client, None).await?;
    let before = root_files(&list);
    // Reste früherer (abgebrochener) Umzüge nicht mit einpacken.
    let names: Vec<String> = before.keys().filter(|n| !is_wings_archive(n)).cloned().collect();
    if names.is_empty() {
        return Ok(());
    }
    // Packen dauert bei großen Servern viele Minuten. Pterodactyl selbst bricht die Anfrage nach
    // etwa 15 Minuten ab, Wings packt aber weiter – dann auf das fertige Archiv warten.
    let file = match p.call_with(reqwest::Method::POST, &format!("{base}/compress"), &p.client, Some(json!({ "root": "/", "files": names })), Duration::from_secs(3600)).await {
        Ok(archive) => archive.pointer("/attributes/name").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("Pterodactyl lieferte kein Archiv"))?.to_string(),
        Err(e) => {
            log(format!("Packen dauert länger ({e:#}) – warte auf das Archiv …"), false);
            wait_for_archive(p, &base, &before).await?
        }
    };
    let result: anyhow::Result<()> = async {
        let dl = p.call(reqwest::Method::GET, &format!("{base}/download?file={}", crate::s3::uri_encode(&format!("/{file}"), true)), &p.client, None).await.context("Download-Link")?;
        let url = dl.pointer("/attributes/url").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("kein Download-Link"))?;
        let resp = p.http.get(url).timeout(Duration::from_secs(12 * 3600)).send().await.context("Wings-Download")?;
        anyhow::ensure!(resp.status().is_success(), "Wings-Download: {}", resp.status());
        let node = s.node(node_id).await.map_err(api_err)?;
        let bid = Uuid::now_v7();
        set(|j| j.phase = "Dateien werden übertragen".into());
        node.put_stream(&format!("/api/servers/{id}/backups/{bid}/receive?temp=true"), reqwest::Body::wrap_stream(resp.bytes_stream())).await.map_err(api_err).context("Übertragen zum Node")?;
        set(|j| j.phase = "Dateien werden entpackt".into());
        let unpacked = unpack(&node, id, bid).await;
        // Das Archiv wird nach dem Entpacken nicht mehr gebraucht – egal wie es ausging, sofort
        // weg damit (der Node löscht es bei `discard` schon selbst; das hier fängt alte Nodes und
        // abgebrochene Abläufe ab). Antwortet der Node gerade nicht: mehrfach versuchen.
        let archive_path = format!("/api/servers/{id}/backups/{bid}");
        if let Err(e) = retry(|| async {
            match node.delete(&archive_path).await {
                Err(ApiError::NotFound) => Ok(()),
                r => r,
            }
        })
        .await
        {
            log(format!("Umzugs-Archiv auf dem Node nicht gelöscht ({e}) – wird später automatisch aufgeräumt"), true);
        }
        unpacked
    }
    .await;
    // Temporäres Archiv in Pterodactyl wieder löschen.
    let _ = p.call(reqwest::Method::POST, &format!("{base}/delete"), &p.client, Some(json!({ "root": "/", "files": [file] }))).await;
    result
}

/// Empfangenes Archiv auf dem Node entpacken und auf das Ende warten.
async fn unpack(node: &crate::node_client::NodeClient, id: Uuid, bid: Uuid) -> anyhow::Result<()> {
    {
        // Der Node ist beim Entpacken großer Server stark ausgelastet: einzelne langsame Antworten
        // sind kein Abbruchgrund – erst wenn er 15 Minuten am Stück nicht antwortet.
        let (restore_path, restore_body) = (format!("/api/servers/{id}/backups/{bid}/restore"), json!({ "paths": [], "discard": true }));
        let started = retry(|| node.post(&restore_path, &restore_body)).await;
        if let Err(e) = started {
            // Kam die Anfrage an und nur die Antwort nicht? Dann läuft das Entpacken bereits.
            let busy = node.get::<Value>(&format!("/api/servers/{id}")).await.is_ok_and(|st| st["state"] != "offline");
            anyhow::ensure!(busy, "Entpacken starten: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut failing_since: Option<std::time::Instant> = None;
        for _ in 0..(12 * 3600) {
            match node.get::<Value>(&format!("/api/servers/{id}")).await {
                Ok(st) => {
                    failing_since = None;
                    if st["state"] == "offline" {
                        break;
                    }
                }
                Err(e) => {
                    let since = *failing_since.get_or_insert_with(std::time::Instant::now);
                    anyhow::ensure!(since.elapsed() < Duration::from_secs(15 * 60), "Node antwortet beim Entpacken nicht mehr: {e}");
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let logs_path = format!("/api/servers/{id}/logs");
        let logs: Vec<String> = retry(|| node.get::<Vec<String>>(&logs_path)).await.map_err(|e| anyhow::anyhow!("Protokoll lesen: {e}"))?;
        let recent: Vec<&String> = logs.iter().rev().take(5).collect();
        if !recent.iter().any(|l| l.contains("Backup wiederhergestellt")) {
            let why = recent.iter().find_map(|l| l.split_once("Wiederherstellung fehlgeschlagen: ").map(|(_, w)| w.to_string())).unwrap_or_else(|| "unbekannter Fehler".into());
            anyhow::bail!("Entpacken: {why}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whmcs_service_number() {
        assert_eq!(whmcs_service(&json!({ "external_id": "123" })), Some(123));
        assert_eq!(whmcs_service(&json!({ "external_id": " 7 " })), Some(7));
        assert_eq!(whmcs_service(&json!({ "external_id": "0" })), None);
        assert_eq!(whmcs_service(&json!({ "external_id": "abc-1" })), None);
        assert_eq!(whmcs_service(&json!({ "external_id": null })), None);
        assert_eq!(whmcs_service(&json!({})), None);
    }

    #[test]
    fn egg_conversion_imports() {
        let e = json!({
            "name": "Paper", "author": "x@y", "description": "d", "docker_images": { "Java 21": "ghcr.io/pterodactyl/yolks:java_21" },
            "startup": "java -jar {{SERVER_JARFILE}}",
            "config": { "files": { "server.properties": { "parser": "properties", "find": { "server-port": "{{server.build.default.port}}" } } }, "startup": { "done": ")! For help" }, "stop": "stop", "logs": {} },
            "script": { "install": "echo hi", "container": "ghcr.io/pterodactyl/installers:alpine", "entry": "ash" },
            "relationships": { "variables": { "data": [ { "attributes": { "name": "Jar", "description": "", "env_variable": "SERVER_JARFILE", "default_value": "server.jar", "user_viewable": true, "user_editable": true, "rules": "required|string" } } ] } }
        });
        let t = nexo_common::template::Template::from_egg_or_template(&egg_to_export(&e)).unwrap();
        assert_eq!(t.images[0].image, "ghcr.io/pterodactyl/yolks:java_21");
        assert_eq!(t.variables[0].env, "SERVER_JARFILE");
        assert_eq!(t.done_markers, vec![")! For help".to_string()]);
        assert!(t.install.is_some() && t.validate().is_ok());
        assert_eq!(clean_username("Max Müller!", 7), "MaxMller");
        assert_eq!(clean_username("ä", 7), "user7");
    }
}
