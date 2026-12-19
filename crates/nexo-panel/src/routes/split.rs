//! Server aufteilen: Ein Kunde teilt die Ressourcen seines Servers (RAM, CPU, Speicher, Backups,
//! Datenbanken) selbst auf weitere Server auf – z. B. 16 GB in Lobby und Survival. Das gebuchte
//! Paket bleibt gleich: Hauptserver + Unterserver ergeben zusammen genau das Paket.
//!
//! Regeln:
//! - nur der Besitzer (oder ein Admin), nur wenn der Hoster es für den Server freigibt (`split_limit`)
//! - Unterserver laufen auf demselben Node, gehören demselben Kunden und können nicht weiter geteilt werden
//! - wählbar sind nur Gems, die für Kunden freigegeben sind und Aufteilen erlauben (Gem-Feld `split`)
//! - unbegrenzte CPU/Speicher des Hauptservers gelten auch für Unterserver (nichts zu verschieben)
//! - wird RAM oder Speicher eines Servers kleiner, prüft das Panel vorher, ob er so viel gerade nutzt

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    routes::{servers::load, validate_variables, with_generated_passwords},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, patch},
    Json, Router,
};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/split", get(overview).post(create))
        .route("/api/servers/{id}/split/{child}", patch(resize).delete(remove))
}

/// Kleinste sinnvolle Werte je Server.
const MIN_CPU: i32 = 10;
const MIN_DISK_MB: i64 = 1024;
const MIB: i64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Res {
    pub memory_mb: i64,
    pub cpu_percent: i32,
    pub disk_mb: i64,
    pub backup_limit: i32,
    pub database_limit: i32,
}

impl Res {
    fn json(&self) -> Value {
        json!({ "memory_mb": self.memory_mb, "cpu_percent": self.cpu_percent, "disk_mb": self.disk_mb, "backup_limit": self.backup_limit, "database_limit": self.database_limit })
    }
}

/// Hauptserver (gesperrt für die Dauer der Transaktion).
#[derive(sqlx::FromRow)]
struct Parent {
    node_id: Uuid,
    owner_id: Uuid,
    name: String,
    parent_id: Option<Uuid>,
    split_limit: i32,
    suspended: bool,
    template_id: Option<Uuid>,
    cpu_class: Option<String>,
    backup_size_mb: i64,
    memory_mb: i64,
    cpu_percent: i32,
    disk_mb: i64,
    backup_limit: i32,
    database_limit: i32,
}

impl Parent {
    fn res(&self) -> Res {
        Res { memory_mb: self.memory_mb, cpu_percent: self.cpu_percent, disk_mb: self.disk_mb, backup_limit: self.backup_limit, database_limit: self.database_limit }
    }
}

const PARENT_COLS: &str = "node_id, owner_id, name, parent_id, split_limit, suspended, template_id, cpu_class, backup_size_mb, memory_mb, cpu_percent, disk_mb, backup_limit, database_limit";

/// Unterserver: id, Name, Node, Gem, RAM, CPU, Speicher, Backups, Datenbanken
type ChildRow = (Uuid, String, Uuid, Option<Uuid>, i64, i32, i64, i32, i32);

fn child_res(c: &ChildRow) -> Res {
    Res { memory_mb: c.4, cpu_percent: c.5, disk_mb: c.6, backup_limit: c.7, database_limit: c.8 }
}

async fn children(db: impl sqlx::PgExecutor<'_>, parent: Uuid) -> ApiResult<Vec<ChildRow>> {
    Ok(sqlx::query_as(
        "SELECT id, name, node_id, template_id, memory_mb, cpu_percent, disk_mb, backup_limit, database_limit FROM servers WHERE parent_id = $1 ORDER BY created_at",
    )
    .bind(parent)
    .fetch_all(db)
    .await?)
}

/// Summe der Unterserver eines Hauptservers (für Up-/Downgrades des Pakets).
pub async fn children_sum(s: &AppState, parent: Uuid) -> ApiResult<Option<Res>> {
    let list = children(&s.db, parent).await?;
    if list.is_empty() {
        return Ok(None);
    }
    Ok(Some(list.iter().map(child_res).fold(Res::default(), |a, c| Res {
        memory_mb: a.memory_mb + c.memory_mb,
        cpu_percent: a.cpu_percent + c.cpu_percent,
        disk_mb: a.disk_mb + c.disk_mb,
        backup_limit: a.backup_limit + c.backup_limit,
        database_limit: a.database_limit + c.database_limit,
    })))
}

pub async fn children_count(s: &AppState, parent: Uuid) -> ApiResult<i64> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers WHERE parent_id = $1").bind(parent).fetch_one(&s.db).await?;
    Ok(n)
}

async fn template(s: &AppState, id: Option<Uuid>) -> ApiResult<Option<Template>> {
    let Some(id) = id else { return Ok(None) };
    let row: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
    Ok(row.and_then(|(d,)| serde_json::from_value(d).ok()))
}

pub fn min_memory(t: Option<&Template>) -> i64 {
    t.and_then(|t| t.min_memory_mb).unwrap_or(0).max(128)
}

/// Prüft, ob ein Server die neuen (kleineren) Grenzen gerade einhält: RAM nur, wenn er läuft,
/// Speicher immer (belegte Dateien verschwinden nicht durch ein kleineres Limit).
async fn check_shrink(s: &AppState, node_id: Uuid, id: Uuid, name: &str, old: &Res, new: &Res) -> ApiResult<()> {
    let mem_down = new.memory_mb < old.memory_mb;
    let disk_down = new.disk_mb > 0 && (old.disk_mb == 0 || new.disk_mb < old.disk_mb);
    if !mem_down && !disk_down {
        return Ok(());
    }
    let live: Value = s.node_quick(node_id, &format!("/api/servers/{id}")).await?;
    if mem_down && live["state"] != "offline" {
        let used = live["stats"]["memory_bytes"].as_i64().unwrap_or(0) / MIB;
        if used + 64 > new.memory_mb {
            return Err(ApiError::Conflict(format!("„{name}“ nutzt gerade {used} MB RAM – bitte zuerst stoppen oder weniger RAM abziehen")));
        }
    }
    if disk_down {
        let used = live["disk"]["used_bytes"].as_i64().unwrap_or(0) / MIB;
        if used + 256 > new.disk_mb {
            return Err(ApiError::Conflict(format!("„{name}“ belegt bereits {used} MB Speicher – erst Dateien löschen oder weniger Speicher abziehen")));
        }
    }
    Ok(())
}

async fn push_limits(s: &AppState, node_id: Uuid, id: Uuid, r: &Res) -> ApiResult<()> {
    s.node(node_id)
        .await?
        .patch(&format!("/api/servers/{id}"), &json!({ "limits": { "memory_mb": r.memory_mb, "cpu_percent": r.cpu_percent, "disk_mb": r.disk_mb } }))
        .await
}

async fn store(tx: &mut sqlx::PgConnection, id: Uuid, r: &Res) -> ApiResult<()> {
    sqlx::query("UPDATE servers_all SET memory_mb = $2, cpu_percent = $3, disk_mb = $4, backup_limit = $5, database_limit = $6 WHERE id = $1")
        .bind(id)
        .bind(r.memory_mb)
        .bind(r.cpu_percent)
        .bind(r.disk_mb)
        .bind(r.backup_limit)
        .bind(r.database_limit)
        .execute(tx)
        .await?;
    Ok(())
}

/// Teilt `want` vom Hauptserver ab (oder gibt mit negativen Werten zurück) und prüft alle Grenzen.
/// Liefert die neuen Werte des Hauptservers und des Unterservers.
fn divide(parent: &Res, child_old: &Res, want: &Res, parent_min_mem: i64, child_min_mem: i64) -> ApiResult<(Res, Res)> {
    let mut child = *want;
    // Unbegrenzte CPU/Speicher: gilt für alle Teile, nichts zu verschieben.
    if parent.cpu_percent == 0 {
        child.cpu_percent = 0;
    }
    if parent.disk_mb == 0 {
        child.disk_mb = 0;
    }
    let p = Res {
        memory_mb: parent.memory_mb - (child.memory_mb - child_old.memory_mb),
        cpu_percent: parent.cpu_percent - (child.cpu_percent - child_old.cpu_percent),
        disk_mb: parent.disk_mb - (child.disk_mb - child_old.disk_mb),
        backup_limit: parent.backup_limit - (child.backup_limit - child_old.backup_limit),
        database_limit: parent.database_limit - (child.database_limit - child_old.database_limit),
    };
    if child.memory_mb < child_min_mem {
        return Err(bad(format!("RAM: mindestens {child_min_mem} MB für dieses Spiel")));
    }
    if p.memory_mb < parent_min_mem {
        return Err(ApiError::Conflict(format!("Dem Hauptserver müssen mindestens {parent_min_mem} MB RAM bleiben")));
    }
    if parent.cpu_percent > 0 {
        if child.cpu_percent < MIN_CPU {
            return Err(bad(format!("CPU: mindestens {MIN_CPU} %")));
        }
        if p.cpu_percent < MIN_CPU {
            return Err(ApiError::Conflict(format!("Dem Hauptserver müssen mindestens {MIN_CPU} % CPU bleiben")));
        }
    }
    if parent.disk_mb > 0 {
        if child.disk_mb < MIN_DISK_MB {
            return Err(bad(format!("Speicher: mindestens {MIN_DISK_MB} MB")));
        }
        if p.disk_mb < MIN_DISK_MB {
            return Err(ApiError::Conflict(format!("Dem Hauptserver müssen mindestens {MIN_DISK_MB} MB Speicher bleiben")));
        }
    }
    if child.backup_limit < 0 || child.database_limit < 0 {
        return Err(bad("Backups und Datenbanken: 0 oder mehr"));
    }
    if p.backup_limit < 0 {
        return Err(ApiError::Conflict("So viele Backups hat das Paket nicht frei".into()));
    }
    if p.database_limit < 0 {
        return Err(ApiError::Conflict("So viele Datenbanken hat das Paket nicht frei".into()));
    }
    Ok((p, child))
}

/// Darf dieses Gem als Unterserver gewählt werden?
fn gem_ok(t: &Template, selectable: bool, admin: bool) -> bool {
    (selectable || admin) && t.split != Some(false)
}

async fn lock_parent(tx: &mut sqlx::PgConnection, s: &AppState, id: Uuid) -> ApiResult<Parent> {
    sqlx::query_as::<_, Parent>(&format!("SELECT {PARENT_COLS} FROM servers_all WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL FOR UPDATE"))
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(tx)
        .await?
        .ok_or(ApiError::NotFound)
}

// ---------------- Übersicht ----------------

async fn overview(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load(&s, &user, id).await?;
    let p: Parent = sqlx::query_as(&format!("SELECT {PARENT_COLS} FROM servers WHERE id = $1")).bind(id).fetch_one(&s.db).await?;
    if let Some(pid) = p.parent_id {
        let parent: Option<(String,)> = sqlx::query_as("SELECT name FROM servers WHERE id = $1").bind(pid).fetch_optional(&s.db).await?;
        return Ok(Json(json!({ "role": "child", "parent": parent.map(|(name,)| json!({ "id": pid, "name": name })) })));
    }
    let list = children(&s.db, id).await?;
    let parent_tpl = template(&s, row.template_id).await?;
    let mut total = p.res();
    let mut items = Vec::new();
    for c in &list {
        let r = child_res(c);
        total.memory_mb += r.memory_mb;
        total.cpu_percent += r.cpu_percent;
        total.disk_mb += r.disk_mb;
        total.backup_limit += r.backup_limit;
        total.database_limit += r.database_limit;
        let tpl: Option<(String, Option<String>)> = match c.3 {
            Some(t) => sqlx::query_as("SELECT name, icon FROM templates WHERE id = $1").bind(t).fetch_optional(&s.db).await?,
            None => None,
        };
        // Adresse für Spieler: „0.0.0.0“ (alle Adressen des Nodes) durch die öffentliche IP ersetzen.
        let addr: Option<(String, i32)> = sqlx::query_as(
            "SELECT CASE WHEN a.ip IN ('0.0.0.0', '::') THEN n.public_ip ELSE a.ip END, a.port FROM allocations a JOIN nodes n ON n.id = a.node_id WHERE a.server_id = $1 AND a.is_primary",
        )
        .bind(c.0)
        .fetch_optional(&s.db)
        .await?;
        let min = min_memory(template(&s, c.3).await?.as_ref());
        items.push(json!({
            "id": c.0, "name": c.1, "limits": r.json(), "min_memory_mb": min,
            "template": tpl.as_ref().map(|t| t.0.clone()),
            "template_icon": crate::routes::design::icon_value(c.3, tpl.as_ref().and_then(|t| t.1.as_deref())),
            "address": addr.map(|(ip, port)| format!("{ip}:{port}")),
        }));
    }
    // Gems, die als Unterserver gewählt werden können.
    let gems: Vec<(Uuid, String, String, Option<String>, Value, bool)> =
        sqlx::query_as("SELECT id, name, category, icon, data, customer_selectable FROM templates WHERE tenant_id = $1 AND (customer_selectable OR $2) ORDER BY category, name")
            .bind(s.tenant_id)
            .bind(user.is_admin)
            .fetch_all(&s.db)
            .await?;
    let gems: Vec<Value> = gems
        .into_iter()
        .filter_map(|(tid, name, category, icon, data, sel)| {
            let t: Template = serde_json::from_value(data).ok()?;
            if !gem_ok(&t, sel, user.is_admin) {
                return None;
            }
            let vars: Vec<Value> = t
                .variables
                .iter()
                .filter(|v| v.customer_editable() || user.is_admin)
                .map(|v| json!({ "env": v.env, "name": v.name, "description": v.description, "default": v.default, "rules": v.rules }))
                .collect();
            Some(json!({ "id": tid, "name": name, "category": category, "icon": crate::routes::design::icon_value(Some(tid), icon.as_deref()), "min_memory_mb": min_memory(Some(&t)), "variables": vars }))
        })
        .collect();
    Ok(Json(json!({
        "role": "parent",
        "limit": p.split_limit,
        "count": list.len(),
        "suspended": p.suspended,
        "own": p.res().json(),
        "own_min_memory_mb": min_memory(parent_tpl.as_ref()),
        "total": total.json(),
        "unlimited": { "cpu": p.cpu_percent == 0, "disk": p.disk_mb == 0 },
        "minimums": { "cpu_percent": MIN_CPU, "disk_mb": MIN_DISK_MB },
        "children": items,
        "gems": gems,
    })))
}

// ---------------- Unterserver anlegen ----------------

#[derive(Deserialize)]
struct CreateReq {
    name: String,
    template_id: Uuid,
    memory_mb: i64,
    #[serde(default)]
    cpu_percent: i32,
    #[serde(default)]
    disk_mb: i64,
    #[serde(default)]
    backup_limit: i32,
    #[serde(default)]
    database_limit: i32,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

async fn create(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<CreateReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    load(&s, &user, id).await?;
    let name = req.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(bad("Name: 1–64 Zeichen"));
    }
    let (data, selectable): (Value, bool) = sqlx::query_as("SELECT data, customer_selectable FROM templates WHERE id = $1 AND tenant_id = $2")
        .bind(req.template_id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or_else(|| bad("Spiel existiert nicht"))?;
    let tpl: Template = serde_json::from_value(data.clone()).map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    if !gem_ok(&tpl, selectable, user.is_admin) {
        return Err(ApiError::Denied("Dieses Spiel kann nicht als Unterserver angelegt werden".into()));
    }
    // Kunden dürfen nur freigegebene Variablen setzen; danach der Gesamtstand gegen alle Regeln.
    validate_variables(&tpl, &req.env, user.is_admin)?;
    let env = validate_variables(&tpl, &with_generated_passwords(&tpl, &req.env), true)?;
    let image = tpl
        .effective_compat()
        .and_then(|c| tpl.check_compat(&crate::routes::servers::current_value(&tpl, &json!(env), &c.variable)))
        .and_then(|c| c.recommended)
        .or_else(|| tpl.images.first().map(|i| i.image.clone()))
        .ok_or_else(|| bad("Gem ohne Image"))?;

    crate::routes::ports::ensure_for(&s, 1).await;
    let sleep_set = crate::routes::sleep::settings(&s).await;
    let parent_node: Option<(Uuid,)> = sqlx::query_as("SELECT node_id FROM servers WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
    let blocked = match parent_node {
        Some((n,)) => crate::routes::ports::blocked_ports(&s, n).await,
        None => crate::routes::ports::ALWAYS_RESERVED.to_vec(),
    };

    let mut tx = s.db.begin().await?;
    let p = lock_parent(&mut tx, &s, id).await?;
    if p.parent_id.is_some() {
        return Err(ApiError::Conflict("Ein Unterserver kann nicht weiter aufgeteilt werden".into()));
    }
    if p.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let existing = children(&mut *tx, id).await?;
    if existing.len() as i32 >= p.split_limit {
        return Err(ApiError::Conflict(if p.split_limit == 0 {
            "Aufteilen ist für diesen Server nicht freigeschaltet".into()
        } else {
            format!("Höchstens {} Unterserver möglich", p.split_limit)
        }));
    }
    let want = Res { memory_mb: req.memory_mb, cpu_percent: req.cpu_percent, disk_mb: req.disk_mb, backup_limit: req.backup_limit, database_limit: req.database_limit };
    let parent_min = min_memory(template(&s, p.template_id).await?.as_ref());
    let (new_parent, child) = divide(&p.res(), &Res::default(), &want, parent_min, min_memory(Some(&tpl)))?;
    check_shrink(&s, p.node_id, id, &p.name, &p.res(), &new_parent).await?;

    let cid = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO servers (id, tenant_id, owner_id, node_id, template_id, name, description, image, env, memory_mb, cpu_percent, disk_mb, cpu_class, backup_limit, database_limit, backup_size_mb, parent_id)
         VALUES ($1, $2, $3, $4, $5, $6, '', $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(cid)
    .bind(s.tenant_id)
    .bind(p.owner_id)
    .bind(p.node_id)
    .bind(req.template_id)
    .bind(&name)
    .bind(&image)
    .bind(json!(env))
    .bind(child.memory_mb)
    .bind(child.cpu_percent)
    .bind(child.disk_mb)
    .bind(&p.cpu_class)
    .bind(child.backup_limit)
    .bind(child.database_limit)
    .bind(p.backup_size_mb)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    store(&mut tx, id, &new_parent).await?;
    let port = crate::routes::ports::pick_free(&mut tx, cid, p.node_id, 1, None, &blocked).await?.into_iter().next();
    let (aid, ip, port) = port.ok_or_else(|| ApiError::Conflict("Auf dem Node ist kein Port mehr frei – bitte den Support kontaktieren".into()))?;
    sqlx::query("UPDATE allocations SET server_id = $1, is_primary = true WHERE id = $2").bind(cid).bind(aid).execute(&mut *tx).await?;

    // Erst speichern (kurze Sperre), dann die Node: Hauptserver verkleinern, Unterserver anlegen.
    // Scheitert das, alles zurückdrehen.
    tx.commit().await?;
    let body = json!({
        "id": cid, "name": name, "template": data, "image": image, "env": env,
        "limits": { "memory_mb": child.memory_mb, "cpu_percent": child.cpu_percent, "disk_mb": child.disk_mb },
        "allocation": { "ip": ip, "port": port, "additional_ports": Vec::<i32>::new() },
        "install": true, "installed": false,
        "sleep": crate::routes::sleep::node_spec(sleep_set, Some(&tpl), None, port),
    });
    let on_node = async {
        push_limits(&s, p.node_id, id, &new_parent).await?;
        match tokio::time::timeout(std::time::Duration::from_secs(30), s.node(p.node_id).await?.post("/api/servers", &body)).await {
            Ok(r) => r.map(|_| ()),
            Err(_) => Err(ApiError::Node("Node antwortet nicht".into())),
        }
    };
    if let Err(e) = on_node.await {
        let _ = push_limits(&s, p.node_id, id, &p.res()).await;
        if let Ok(n) = s.node(p.node_id).await {
            let _ = n.delete(&format!("/api/servers/{cid}")).await;
        }
        let undo = async {
            let mut tx = s.db.begin().await?;
            sqlx::query("DELETE FROM servers_all WHERE id = $1").bind(cid).execute(&mut *tx).await?;
            store(&mut tx, id, &p.res()).await?;
            tx.commit().await?;
            ApiResult::Ok(())
        };
        if let Err(u) = undo.await {
            tracing::error!(server = %id, "Aufteilen zurückdrehen: {u}");
        }
        return Err(e);
    }
    s.server_states.lock().unwrap().insert(cid, ("offline".into(), false));
    s.audit(Some(user.id), Some(id), "server.split", json!({ "child": cid, "name": name, "limits": child.json() })).await;
    s.audit(Some(user.id), Some(cid), "server.create", json!({ "name": name, "parent": id })).await;
    crate::webhooks::emit(&s, "server.created", json!({ "server_id": cid, "parent_id": id, "owner_id": p.owner_id, "address": format!("{ip}:{port}") })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": cid, "address": format!("{ip}:{port}"), "parent": new_parent.json() }))))
}

// ---------------- Ressourcen verschieben ----------------

#[derive(Deserialize)]
struct ResizeReq {
    memory_mb: i64,
    #[serde(default)]
    cpu_percent: i32,
    #[serde(default)]
    disk_mb: i64,
    #[serde(default)]
    backup_limit: i32,
    #[serde(default)]
    database_limit: i32,
}

async fn resize(user: CurrentUser, State(s): State<AppState>, Path((id, child_id)): Path<(Uuid, Uuid)>, Json(req): Json<ResizeReq>) -> ApiResult<Json<Value>> {
    load(&s, &user, id).await?;
    let mut tx = s.db.begin().await?;
    let p = lock_parent(&mut tx, &s, id).await?;
    if p.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let c = lock_parent(&mut tx, &s, child_id).await?;
    if c.parent_id != Some(id) {
        return Err(ApiError::NotFound);
    }
    let want = Res { memory_mb: req.memory_mb, cpu_percent: req.cpu_percent, disk_mb: req.disk_mb, backup_limit: req.backup_limit, database_limit: req.database_limit };
    let parent_min = min_memory(template(&s, p.template_id).await?.as_ref());
    let child_min = min_memory(template(&s, c.template_id).await?.as_ref());
    let (new_parent, new_child) = divide(&p.res(), &c.res(), &want, parent_min, child_min)?;
    if new_child == c.res() {
        return Ok(Json(json!({ "parent": p.res().json(), "child": c.res().json() })));
    }
    // Liegt der Unterserver (nach einem Umzug) auf einem anderen Node, braucht der dort Platz.
    if c.node_id != p.node_id && new_child.memory_mb > c.memory_mb {
        let (free,): (i64,) = sqlx::query_as(
            "SELECT n.memory_mb * n.overbook_percent / 100 - COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id AND v.id <> $2), 0)::BIGINT FROM nodes n WHERE n.id = $1",
        )
        .bind(c.node_id)
        .bind(child_id)
        .fetch_one(&mut *tx)
        .await?;
        if new_child.memory_mb > free {
            return Err(ApiError::Conflict(format!("Der Node des Unterservers hat nur noch {free} MB RAM frei")));
        }
    }
    check_shrink(&s, p.node_id, id, &p.name, &p.res(), &new_parent).await?;
    check_shrink(&s, c.node_id, child_id, &c.name, &c.res(), &new_child).await?;
    // Erst verkleinern, dann vergrößern – so ist zu keinem Zeitpunkt mehr vergeben als gebucht.
    let child_grows = new_child.memory_mb > c.memory_mb || new_child.cpu_percent > c.cpu_percent || new_child.disk_mb > c.disk_mb;
    let steps = if child_grows {
        [(p.node_id, id, new_parent, p.res()), (c.node_id, child_id, new_child, c.res())]
    } else {
        [(c.node_id, child_id, new_child, c.res()), (p.node_id, id, new_parent, p.res())]
    };
    push_limits(&s, steps[0].0, steps[0].1, &steps[0].2).await?;
    if let Err(e) = push_limits(&s, steps[1].0, steps[1].1, &steps[1].2).await {
        let _ = push_limits(&s, steps[0].0, steps[0].1, &steps[0].3).await;
        return Err(e);
    }
    store(&mut tx, id, &new_parent).await?;
    store(&mut tx, child_id, &new_child).await?;
    tx.commit().await?;
    s.audit(Some(user.id), Some(child_id), "server.split_resize", json!({ "from": c.res().json(), "to": new_child.json() })).await;
    Ok(Json(json!({ "parent": new_parent.json(), "child": new_child.json() })))
}

// ---------------- Unterserver löschen ----------------

#[derive(Deserialize)]
struct RemoveReq {
    /// Name des Unterservers zur Bestätigung
    confirm: String,
}

async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, child_id)): Path<(Uuid, Uuid)>, Query(req): Query<RemoveReq>) -> ApiResult<StatusCode> {
    let row = load(&s, &user, id).await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let c: Option<(String, Option<Uuid>)> = sqlx::query_as("SELECT name, parent_id FROM servers WHERE id = $1").bind(child_id).fetch_optional(&s.db).await?;
    let (name, parent) = c.ok_or(ApiError::NotFound)?;
    if parent != Some(id) {
        return Err(ApiError::NotFound);
    }
    if req.confirm.trim() != name {
        return Err(bad("Zur Bestätigung den Namen des Unterservers eingeben"));
    }
    // Endgültig löschen (Kunde hat bestätigt); die Ressourcen gehen dabei an den Hauptserver zurück.
    crate::routes::admin::remove_server(&s, child_id).await?;
    s.audit(Some(user.id), Some(id), "server.split_remove", json!({ "child": child_id, "name": name })).await;
    crate::webhooks::emit(&s, "server.deleted", json!({ "server_id": child_id, "parent_id": id, "restorable": false })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Ressourcen eines endgültig gelöschten Unterservers an den Hauptserver zurückgeben (nur wenn der
/// Hauptserver noch aktiv ist). Im Papierkorb behält ein Unterserver seine Ressourcen – so kann er
/// ohne Überbuchung wiederhergestellt werden.
pub async fn give_back(s: &AppState, parent_id: Uuid, r: Res) -> ApiResult<()> {
    let mut tx = s.db.begin().await?;
    let Ok(p) = lock_parent(&mut tx, s, parent_id).await else {
        return Ok(());
    };
    let new = Res {
        memory_mb: p.memory_mb + r.memory_mb,
        cpu_percent: if p.cpu_percent == 0 { 0 } else { p.cpu_percent + r.cpu_percent },
        disk_mb: if p.disk_mb == 0 { 0 } else { p.disk_mb + r.disk_mb },
        backup_limit: p.backup_limit + r.backup_limit,
        database_limit: p.database_limit + r.database_limit,
    };
    store(&mut tx, parent_id, &new).await?;
    tx.commit().await?;
    if let Err(e) = push_limits(s, p.node_id, parent_id, &new).await {
        tracing::warn!(server = %parent_id, "Ressourcen zurückgegeben, Node nicht erreichbar: {e}");
    }
    Ok(())
}

/// Hauptserver und Ressourcen eines Servers (auch im Papierkorb), falls er ein Unterserver ist.
pub async fn parent_of(s: &AppState, id: Uuid) -> ApiResult<Option<(Uuid, Res)>> {
    let row: Option<(Option<Uuid>, i64, i32, i64, i32, i32)> =
        sqlx::query_as("SELECT parent_id, memory_mb, cpu_percent, disk_mb, backup_limit, database_limit FROM servers_all WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
    Ok(row.and_then(|(p, m, c, d, b, db)| p.map(|p| (p, Res { memory_mb: m, cpu_percent: c, disk_mb: d, backup_limit: b, database_limit: db }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(m: i64, c: i32, d: i64, b: i32, db: i32) -> Res {
        Res { memory_mb: m, cpu_percent: c, disk_mb: d, backup_limit: b, database_limit: db }
    }

    #[test]
    fn divides_and_keeps_package() {
        let (p, c) = divide(&r(16384, 400, 50000, 6, 4), &Res::default(), &r(4096, 100, 10000, 2, 1), 1024, 1024).unwrap();
        assert_eq!(p, r(12288, 300, 40000, 4, 3));
        assert_eq!(c, r(4096, 100, 10000, 2, 1));
        // Zurückgeben: Unterserver kleiner → Hauptserver größer
        let (p2, c2) = divide(&p, &c, &r(2048, 50, 5000, 0, 0), 1024, 1024).unwrap();
        assert_eq!(p2, r(14336, 350, 45000, 6, 4));
        assert_eq!(c2, r(2048, 50, 5000, 0, 0));
    }

    #[test]
    fn rejects_overdraw_and_minimums() {
        let parent = r(4096, 200, 20000, 1, 0);
        assert!(divide(&parent, &Res::default(), &r(3584, 50, 2000, 0, 0), 1024, 512).is_err(), "Hauptserver unter Mindest-RAM");
        assert!(divide(&parent, &Res::default(), &r(256, 50, 2000, 0, 0), 512, 512).is_err(), "Unterserver unter Mindest-RAM des Spiels");
        assert!(divide(&parent, &Res::default(), &r(1024, 195, 2000, 0, 0), 512, 512).is_err(), "CPU überzogen");
        assert!(divide(&parent, &Res::default(), &r(1024, 50, 19500, 0, 0), 512, 512).is_err(), "Speicher überzogen");
        assert!(divide(&parent, &Res::default(), &r(1024, 50, 2000, 2, 0), 512, 512).is_err(), "Backups überzogen");
        assert!(divide(&parent, &Res::default(), &r(1024, 50, 2000, 0, 1), 512, 512).is_err(), "Datenbanken überzogen");
        assert!(divide(&parent, &Res::default(), &r(1024, 50, 2000, -1, 0), 512, 512).is_err(), "negativ");
    }

    #[test]
    fn unlimited_stays_unlimited() {
        let (p, c) = divide(&r(8192, 0, 0, 2, 1), &Res::default(), &r(2048, 300, 9999, 1, 0), 512, 512).unwrap();
        assert_eq!((p.cpu_percent, p.disk_mb, c.cpu_percent, c.disk_mb), (0, 0, 0, 0));
        assert_eq!(p.memory_mb, 6144);
    }
}
