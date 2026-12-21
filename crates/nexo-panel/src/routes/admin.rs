//! Administration: Nodes, Ports, Vorlagen, Benutzer und Server anlegen.

use crate::{
    auth::{hash_password, validate_password, AdminUser},
    error::{bad, ApiError, ApiResult},
    node_client::NodeClient,
    routes::validate_variables,
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::future::join_all;
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap}, time::Duration};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/overview", get(overview))
        .route("/api/admin/nodes", get(list_nodes).post(create_node))
        .route("/api/admin/nodes/{id}", delete(delete_node).patch(update_node))
        .route("/api/admin/nodes/join-token", post(create_join_token))
        .route("/api/admin/nodes/{id}/allocations", get(list_allocations).post(add_allocations))
        .route("/api/admin/allocations/{id}", delete(delete_allocation))
        .route("/api/admin/templates", get(list_templates).post(import_template))
        .route("/api/admin/templates/preview", post(preview_template))
        .route("/api/admin/templates/{id}", get(get_template).put(update_template).delete(delete_template))
        .route("/api/admin/users", get(list_users).post(create_user))
        .route("/api/admin/users/{id}", get(get_user).patch(update_user).delete(delete_user))
        .route("/api/admin/servers", get(list_servers).post(create_server))
        .route("/api/admin/servers/{id}", delete(delete_server).patch(update_server))
        .route("/api/admin/servers/{id}/suspend", post(suspend_server))
}

async fn overview(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let (nodes, servers, users, templates): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM nodes WHERE tenant_id = $1), (SELECT count(*) FROM servers WHERE tenant_id = $1),
                (SELECT count(*) FROM users WHERE tenant_id = $1), (SELECT count(*) FROM templates WHERE tenant_id = $1)",
    )
    .bind(s.tenant_id)
    .fetch_one(&s.db)
    .await?;
    Ok(Json(json!({ "nodes": nodes, "servers": servers, "users": users, "templates": templates })))
}

type AllocRow = (Uuid, String, i32, Option<Uuid>, Option<String>, bool);
type UserRow = (Uuid, String, String, bool, bool, Option<chrono::DateTime<chrono::Utc>>, i64, Option<String>, bool);
type ServerListRow = (Uuid, String, String, String, String, i64, bool, Option<String>, Option<String>, Uuid, i32, i64, Option<String>, Option<Uuid>, Option<String>, Vec<i64>);

// ---------------- Nodes ----------------

#[derive(Deserialize)]
pub struct NodeReq {
    pub name: String,
    pub url: String,
    pub token: String,
    #[serde(default)]
    pub public_ip: Option<String>,
    pub memory_mb: i64,
    pub disk_mb: i64,
    /// SHA-256 des Node-Zertifikats (Ausgabe von `nexo-node fingerprint`); Pflicht bei https.
    #[serde(default)]
    pub fingerprint: Option<String>,
}

fn validate_url(url: &str) -> ApiResult<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 255 {
        return Err(bad("URL muss mit http:// oder https:// beginnen"));
    }
    Ok(())
}

async fn create_node(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<NodeReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let (id, system) = register_node(&s, Some(admin.id), req).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "system": system }))))
}

/// Legt einen Node an – gemeinsam für das Admin-Formular und den Beitritt per Einmal-Link.
/// Testet die Verbindung (mit Zertifikats-Pinning) und verknüpft den Node.
pub async fn register_node(s: &AppState, actor: Option<Uuid>, req: NodeReq) -> ApiResult<(Uuid, Value)> {
    validate_url(&req.url)?;
    if req.name.trim().is_empty() || req.name.len() > 64 || req.memory_mb <= 0 {
        return Err(bad("Name (max. 64 Zeichen) und Arbeitsspeicher sind Pflicht"));
    }
    let fingerprint = match req.fingerprint.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(fp) => Some(crate::pinning::format_fingerprint(&crate::pinning::parse_fingerprint(fp).map_err(|e| bad(e.to_string()))?)),
        None => None,
    };
    // Verbindung testen, bevor gespeichert wird.
    let client = NodeClient::new(req.url.clone(), req.token.clone(), fingerprint.as_deref()).map_err(|e| bad(e.to_string()))?;
    let system: Value = client.get("/api/system").await.map_err(|e| bad(format!("Node-Test fehlgeschlagen: {e}")))?;
    let id = Uuid::now_v7();
    let mut tx = s.db.begin().await?;
    sqlx::query(
        "INSERT INTO nodes (id, tenant_id, name, url, token_enc, public_ip, memory_mb, disk_mb, tls_fingerprint, last_seen_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(req.name.trim())
    .bind(req.url.trim_end_matches('/'))
    .bind(s.secrets.encrypt(&req.token)?)
    .bind(req.public_ip.unwrap_or_else(|| "0.0.0.0".into()))
    .bind(req.memory_mb)
    .bind(req.disk_mb)
    .bind(&fingerprint)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if let Err(e) = s.link_node(id).await {
        tracing::warn!(node = %id, "Panel-Adresse an Node übermitteln: {e}");
    }
    s.audit(actor, None, "node.create", json!({ "node": id, "name": req.name.trim() })).await;
    crate::routes::cpu::record(s, id, &system).await;
    Ok((id, system))
}

/// Einmal-Link, mit dem sich ein frisch installierter Node selbst anmeldet (1 h gültig).
async fn create_join_token(AdminUser(admin): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let token = crate::crypto::random_token(24);
    let expires = chrono::Utc::now() + chrono::Duration::hours(1);
    sqlx::query("INSERT INTO node_join_tokens (token_hash, tenant_id, created_by, expires_at) VALUES ($1, $2, $3, $4)")
        .bind(crate::crypto::sha256_hex(&token))
        .bind(s.tenant_id)
        .bind(admin.id)
        .bind(expires)
        .execute(&s.db)
        .await?;
    // Beitrittslink immer mit der festen Panel-Adresse (HTTPS), nie mit der Adresse, über die der
    // Admin gerade zufällig surft (z. B. http://<IP>) – der Link transportiert das Node-Token.
    Ok(Json(json!({ "token": token, "expires_at": expires, "installer_url": nexo_common::release_url("install.sh"), "join_url": format!("{}/api/join/{token}", s.public_url()) })))
}

#[derive(Deserialize)]
struct NodePatch {
    maintenance: Option<bool>,
    memory_mb: Option<i64>,
    disk_mb: Option<i64>,
    /// IPv6 für Gameserver auf diesem Node an/aus.
    ipv6: Option<bool>,
    /// CPU-Klasse fest setzen (`standard`, `performance`, `highend`) oder `auto` (nach Takt).
    cpu_class: Option<String>,
    /// Überbuchung in Prozent (100 = keine, bis zum eingestellten Maximum).
    overbook_percent: Option<i32>,
    /// Datei-Cache höchstens so viel Prozent vom RAM (0 = aus, 10–90). Wichtig für Nodes als VM,
    /// deren Host den Cache als belegten RAM zählt. Gespeichert wird auf dem Node selbst.
    cache_limit_percent: Option<u8>,
}

async fn update_node(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(p): Json<NodePatch>) -> ApiResult<StatusCode> {
    if let Some(on) = p.ipv6 {
        s.node(id).await?.put_json("/api/network", &json!({ "ipv6": on })).await?;
        crate::routes::servers::forget_ipv6(id);
        s.audit(Some(admin.id), None, "node.ipv6", json!({ "node": id, "ipv6": on })).await;
    }
    if let Some(pct) = p.cache_limit_percent {
        if !(pct == 0 || (10..=90).contains(&pct)) {
            return Err(bad("Cache-Grenze: 0 (aus) oder 10–90 %"));
        }
        match s.node(id).await?.put_json("/api/cache", &json!({ "limit_percent": pct })).await {
            Err(ApiError::NotFound) => return Err(ApiError::Conflict("Der Node kennt diese Einstellung noch nicht – bitte zuerst den Node aktualisieren".into())),
            r => r?,
        };
        s.audit(Some(admin.id), None, "node.cache_limit", json!({ "node": id, "percent": pct })).await;
    }
    let cpu_class = match p.cpu_class.as_deref() {
        None => None,
        Some("auto") => Some(""),
        Some(c) => Some(crate::routes::cpu::parse_class(Some(c))?.ok_or_else(|| bad("cpu_class: auto, standard, performance oder highend"))?),
    };
    if let Some(pct) = p.overbook_percent {
        let max = crate::routes::capacity::settings(&s).await?.max_percent;
        if !(100..=max).contains(&pct) {
            return Err(bad(format!("Überbuchung: 100–{max} % (Maximum in den Einstellungen)")));
        }
        s.audit(Some(admin.id), None, "node.overbook", json!({ "node": id, "percent": pct })).await;
    }
    let r = sqlx::query(
        "UPDATE nodes SET maintenance = COALESCE($3, maintenance), memory_mb = COALESCE($4, memory_mb), disk_mb = COALESCE($5, disk_mb),
                cpu_class = CASE WHEN $6::text IS NULL THEN cpu_class WHEN $6 = '' THEN NULL ELSE $6 END,
                overbook_percent = COALESCE($7, overbook_percent),
                overbook_changed_at = CASE WHEN $7::int IS NULL THEN overbook_changed_at ELSE now() END
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(p.maintenance)
    .bind(p.memory_mb)
    .bind(p.disk_mb)
    .bind(cpu_class)
    .bind(p.overbook_percent)
    .execute(&s.db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(sqlx::FromRow)]
struct NodeRow {
    id: Uuid,
    name: String,
    url: String,
    public_ip: String,
    memory_mb: i64,
    disk_mb: i64,
    maintenance: bool,
    servers: i64,
    memory_used: i64,
    ports_free: i64,
    ports_total: i64,
    cpu_model: String,
    cpu_mhz: i32,
    cpu_class: Option<String>,
    overbook_percent: i32,
    cpu_cores: i32,
    cpu_booked: i64,
    load30: Option<f64>,
}

#[derive(Deserialize)]
struct NodeListQuery {
    /// `live=0`: ohne Live-Abfrage der Nodes (z. B. für Auswahllisten) – deutlich schneller.
    live: Option<u8>,
}

async fn list_nodes(AdminUser(_): AdminUser, State(s): State<AppState>, Query(q): Query<NodeListQuery>) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<NodeRow> = sqlx::query_as(&format!(
        "SELECT n.id, n.name, n.url, n.public_ip, n.memory_mb, n.disk_mb, n.maintenance,
                (SELECT count(*) FROM servers v WHERE v.node_id = n.id) AS servers,
                COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT AS memory_used,
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL) AS ports_free,
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id) AS ports_total,
                n.cpu_model, n.cpu_mhz, n.cpu_class, n.overbook_percent, n.cpu_cores,
                {}::BIGINT AS cpu_booked, {} AS load30
         FROM nodes n WHERE n.tenant_id = $1 ORDER BY n.name",
        crate::routes::cpu::CPU_BOOKED_SQL,
        crate::routes::cpu::CPU_LOAD30_SQL,
    ))
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    // Live-Status aller Nodes parallel abfragen (max. 3 s).
    let want_live = q.live != Some(0);
    let live = join_all(rows.iter().map(|r| {
        let s = s.clone();
        let id = r.id;
        async move {
            if !want_live {
                return None;
            }
            s.node_timed::<Value>(id, "/api/system", Duration::from_secs(3)).await.ok()
        }
    }))
    .await;
    // Live gemeldeten Prozessor übernehmen (z. B. nach Hardware-Wechsel oder Node-Update).
    let cfg = crate::routes::cpu::settings(&s).await?;
    let placement = crate::routes::capacity::settings(&s).await?;
    let usage = crate::routes::capacity::usage_stats(&s).await?;
    let mut rows = rows;
    for (r, sys) in rows.iter_mut().zip(&live) {
        if let Some(host) = sys.as_ref().and_then(|v| v.get("host")) {
            let model = host.get("cpu_model").and_then(Value::as_str).unwrap_or("");
            let mhz = host.get("cpu_mhz").and_then(Value::as_i64).unwrap_or(0) as i32;
            if (!model.is_empty() || mhz > 0) && (model != r.cpu_model || mhz != r.cpu_mhz) {
                crate::routes::cpu::record(&s, r.id, sys.as_ref().unwrap()).await;
                r.cpu_model = model.chars().take(120).collect();
                r.cpu_mhz = mhz;
            }
            // Kernzahl gleich übernehmen – sonst steht ein neuer Node bis zur nächsten Messung
            // (bis zu 5 Minuten) mit „0 Kerne frei“ da.
            let cpus = host.get("cpus").and_then(Value::as_i64).unwrap_or(0) as i32;
            if cpus > 0 && cpus != r.cpu_cores {
                let _ = sqlx::query("UPDATE nodes SET cpu_cores = $2 WHERE id = $1").bind(r.id).bind(cpus).execute(&s.db).await;
                r.cpu_cores = cpus;
            }
        }
    }
    Ok(Json(
        rows.into_iter()
            .zip(live)
            .map(|(r, sys)| {
                let class = crate::routes::cpu::class_of(r.cpu_mhz, r.cpu_class.as_deref(), &cfg);
                let capacity = r.memory_mb * r.overbook_percent as i64 / 100;
                let stats = usage.get(&r.id);
                let rec = crate::routes::capacity::recommend(r.overbook_percent, r.memory_mb, r.memory_used, stats, &placement);
                json!({
                    "id": r.id, "name": r.name, "url": r.url, "public_ip": r.public_ip,
                    "memory_mb": r.memory_mb, "disk_mb": r.disk_mb, "maintenance": r.maintenance,
                    "servers": r.servers, "memory_used_mb": r.memory_used,
                    "ports_free": r.ports_free, "ports_total": r.ports_total,
                    "online": sys.is_some(), "system": sys,
                    "cpu": {
                        "model": r.cpu_model, "mhz": r.cpu_mhz, "class": class, "fixed": r.cpu_class.is_some(),
                        // Vergeben = Summe der Server-Limits (ohne Limit = 1 Kern); Kapazität = Kerne × Grenze.
                        "cores": r.cpu_cores, "booked_percent": r.cpu_booked,
                        "capacity_percent": r.cpu_cores as i64 * placement.cpu_max_percent as i64,
                        "load30": r.load30.map(|v| (v * 10.0).round() / 10.0),
                        "load_limit": placement.cpu_load_limit,
                    },
                    "overbook": {
                        "percent": r.overbook_percent, "capacity_mb": capacity,
                        "measured_hours": stats.map(|s| s.hours.round()),
                        "used_of_booked_p95": stats.and_then(|s| s.ratio_p95).map(|v| (v * 100.0).round()),
                        "memory_p95": stats.map(|s| s.mem_p95.round()), "load_p95": stats.map(|s| s.load_p95.round()),
                        "recommendation": rec,
                    },
                })
            })
            .collect(),
    ))
}

async fn delete_node(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers WHERE node_id = $1").bind(id).fetch_one(&s.db).await?;
    if count > 0 {
        return Err(ApiError::Conflict(format!("Auf dem Node liegen noch {count} Server")));
    }
    let (trashed,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers_all WHERE node_id = $1").bind(id).fetch_one(&s.db).await?;
    if trashed > 0 {
        return Err(ApiError::Conflict(format!("Im Papierkorb liegen noch {trashed} Server dieses Nodes – bitte endgültig löschen oder wiederherstellen")));
    }
    let r = sqlx::query("DELETE FROM nodes WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    s.forget_node(id);
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "node.delete", json!({ "node": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Ports ----------------

#[derive(Deserialize)]
struct AllocReq {
    ip: String,
    /// z. B. "25565-25600, 27015"
    ports: String,
}

fn parse_ports(spec: &str) -> ApiResult<Vec<u16>> {
    let mut out = Vec::new();
    for part in spec.split([',', ' ']).filter(|p| !p.trim().is_empty()) {
        let part = part.trim();
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u16, u16) = (a.trim().parse().map_err(|_| bad(format!("ungültiger Port {part}")))?, b.trim().parse().map_err(|_| bad(format!("ungültiger Port {part}")))?);
        if a == 0 || b < a {
            return Err(bad(format!("ungültiger Bereich {part}")));
        }
        out.extend(a..=b);
        if out.len() > 2000 {
            return Err(bad("maximal 2000 Ports auf einmal"));
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

async fn add_allocations(AdminUser(_): AdminUser, State(s): State<AppState>, Path(node_id): Path<Uuid>, Json(req): Json<AllocReq>) -> ApiResult<Json<Value>> {
    req.ip.parse::<std::net::IpAddr>().map_err(|_| bad("ungültige IP"))?;
    s.node(node_id).await?;
    let wanted: Vec<i32> = parse_ports(&req.ports)?.into_iter().map(i32::from).collect();
    // Nicht doppelt vergeben: Ports, die der Node schon hat (gleiche IP, oder eine der beiden
    // gilt für alle Adressen), und Ports, die der Node selbst bzw. ein Programm des Hosts belegt.
    let taken: Vec<i32> = sqlx::query_scalar(
        "SELECT DISTINCT port FROM allocations WHERE node_id = $1 AND port = ANY($2)
           AND (ip = $3 OR ip IN ('0.0.0.0', '', '::') OR $3 IN ('0.0.0.0', '', '::'))",
    )
    .bind(node_id)
    .bind(&wanted)
    .bind(&req.ip)
    .fetch_all(&s.db)
    .await?;
    let blocked = crate::routes::ports::blocked_ports(&s, node_id).await;
    let (ports, skipped): (Vec<i32>, Vec<i32>) = wanted.into_iter().partition(|p| !taken.contains(p) && !blocked.contains(p));
    let busy: Vec<i32> = skipped.iter().copied().filter(|p| blocked.contains(p)).collect();
    let duplicate: Vec<i32> = skipped.iter().copied().filter(|p| !blocked.contains(p)).collect();
    // Ein einziges INSERT für alle Ports (statt eines pro Port).
    let added = sqlx::query("INSERT INTO allocations (id, node_id, ip, port) SELECT gen_random_uuid(), $1, $2, p FROM unnest($3::int[]) AS p ON CONFLICT DO NOTHING")
        .bind(node_id)
        .bind(&req.ip)
        .bind(&ports)
        .execute(&s.db)
        .await?
        .rows_affected();
    Ok(Json(json!({ "added": added, "skipped_busy": busy, "skipped_duplicate": duplicate })))
}

async fn list_allocations(AdminUser(_): AdminUser, State(s): State<AppState>, Path(node_id): Path<Uuid>) -> ApiResult<Json<Value>> {
    // `conflict`: vergebener Port, den auch ein anderer Server hat oder der dem Node selbst gehört.
    let rows: Vec<AllocRow> = sqlx::query_as(&format!(
        "SELECT a.id, a.ip, a.port, a.server_id, v.name,
                a.server_id IS NOT NULL AND (a.port = ANY($2) OR EXISTS (
                    SELECT 1 FROM allocations b WHERE {} AND b.server_id IS NOT NULL AND b.server_id <> a.server_id))
         FROM allocations a LEFT JOIN servers v ON v.id = a.server_id
         WHERE a.node_id = $1 ORDER BY a.ip, a.port",
        crate::routes::ports::OVERLAP_SQL
    ))
    .bind(node_id)
    .bind(crate::routes::ports::foreign_ports(&s, node_id).await)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, ip, port, sid, sname, conflict)| json!({"id": id, "ip": ip, "port": port, "server_id": sid, "server_name": sname, "conflict": conflict}))
        .collect::<Vec<_>>())))
}

async fn delete_allocation(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM allocations WHERE id = $1 AND server_id IS NULL").bind(id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::Conflict("Port ist belegt oder existiert nicht".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Vorlagen ----------------

#[derive(Deserialize)]
pub(crate) struct ImportReq {
    #[serde(default)]
    pub(crate) category: Option<String>,
    /// NexoraGamePanel-Vorlage oder Pterodactyl-/Pelican-Egg.
    pub(crate) data: Value,
}

fn clean_category(c: Option<String>) -> ApiResult<String> {
    let c = c.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).unwrap_or_else(|| "Allgemein".into());
    if c.chars().count() > 60 {
        return Err(bad("Kategorie: höchstens 60 Zeichen"));
    }
    Ok(c)
}

/// Gem importieren: NexoraGamePanel-Gem (`nexoforge/v1`) oder Pterodactyl-/Pelican-Egg (wird umgewandelt).
/// Vorschau vor dem Import: was aus der Datei wird und was danach nicht (vollständig) funktioniert.
/// Speichert nichts.
async fn preview_template(AdminUser(_): AdminUser, Json(req): Json<ImportReq>) -> ApiResult<Json<Value>> {
    let source = nexo_common::template::egg_format(&req.data);
    let t = Template::from_egg_or_template(&req.data).map_err(|e| bad(format!("Gem ungültig: {e:#}")))?;
    t.validate().map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    Ok(Json(json!({
        "name": t.name,
        "description": t.description,
        "source": if source.is_some() { "egg" } else { "gem" },
        "source_format": source,
        "images": t.images,
        "variables": t.variables.iter().map(|v| json!({ "name": v.name, "env": v.env, "default": v.default, "user_editable": v.user_editable })).collect::<Vec<_>>(),
        "startup": t.startup,
        "install": t.install.is_some(),
        "config_files": t.config_files.len(),
        "warnings": t.import_warnings(),
    })))
}

pub(crate) async fn import_template(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<ImportReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let source = nexo_common::template::egg_format(&req.data);
    let mut t = Template::from_egg_or_template(&req.data).map_err(|e| bad(format!("Gem ungültig: {e:#}")))?;
    t.validate().map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    // Mitgebrachtes Symbol übernehmen (nur mitgelieferte), sonst passend zum Namen wählen.
    let icon = t.icon.take().filter(|i| crate::routes::design::icon_value(None, Some(i)).is_some()).or_else(|| crate::routes::design::auto_icon(&t.name));
    let category = clean_category(req.category)?;
    let id = Uuid::now_v7();
    // Gems liegen nur in der Datenbank dieses Panels – sie werden nirgendwohin übertragen.
    sqlx::query("INSERT INTO templates (id, tenant_id, name, category, data, icon, source, source_format) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(&t.name)
        .bind(&category)
        .bind(serde_json::to_value(&t).map_err(anyhow::Error::from)?)
        .bind(&icon)
        .bind(if source.is_some() { "egg" } else { "gem" })
        .bind(&source)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "template.import", json!({ "template": id, "name": t.name, "source": source.as_deref().unwrap_or("gem") })).await;
    crate::prefetch::spawn_all(&s);
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "name": t.name, "images": t.images.len(), "variables": t.variables.len(), "source": if source.is_some() { "egg" } else { "gem" }, "warnings": t.import_warnings() }))))
}

/// id, Name, Kategorie, Daten, Symbol, für Kunden wählbar, Herkunft, Egg-Format
type TplRow = (Uuid, String, String, Value, Option<String>, bool, String, Option<String>);

async fn list_templates(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<TplRow> = sqlx::query_as("SELECT id, name, category, data, icon, customer_selectable, source, source_format FROM templates WHERE tenant_id = $1 ORDER BY category, name")
        .bind(s.tenant_id)
        .fetch_all(&s.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, category, data, icon, selectable, source, source_format)| {
                json!({
                    "id": id, "name": name, "category": category, "selectable": selectable, "source": source, "source_format": source_format,
                    "icon": crate::routes::design::icon_value(Some(id), icon.as_deref()),
                    "description": data.get("description"),
                    "images": data.get("images"),
                    "variables": data.get("variables"),
                    "has_install": data.get("install").is_some_and(|i| !i.is_null()),
                })
            })
            .collect(),
    ))
}

/// Gem als `nexoforge/v1` (zum Bearbeiten und Exportieren) – mit mitgeliefertem Symbol und Kategorie.
async fn get_template(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row: Option<(Value, Option<String>, String)> =
        sqlx::query_as("SELECT data, icon, category FROM templates WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (mut data, icon, category) = row.ok_or(ApiError::NotFound)?;
    if let Some(icon) = icon.filter(|i| i.starts_with("builtin:")) {
        data["icon"] = json!(icon);
    }
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers WHERE template_id = $1").bind(id).fetch_one(&s.db).await?;
    Ok(Json(json!({ "data": data, "category": category, "servers": count })))
}

#[derive(Deserialize)]
struct UpdateTemplateReq {
    #[serde(default)]
    category: Option<String>,
    /// Vollständiges Gem im Format `nexoforge/v1`.
    data: Value,
}

/// Gem speichern und an alle Server weitergeben, die es nutzen (gilt ab dem nächsten Start).
async fn update_template(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<UpdateTemplateReq>) -> ApiResult<Json<Value>> {
    if req.data.get("format").and_then(Value::as_str) != Some(nexo_common::template::FORMAT) {
        return Err(bad(format!("Nur Gems im Format {} können gespeichert werden", nexo_common::template::FORMAT)));
    }
    let t: Template = serde_json::from_value(req.data).map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    t.validate().map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    let category = clean_category(req.category)?;
    let (n, failed) = save_template(&s, id, t, &category).await?;
    s.audit(Some(admin.id), None, "template.update", json!({ "template": id, "servers": n, "failed": failed })).await;
    Ok(Json(json!({ "id": id, "servers_updated": n - failed, "servers_failed": failed })))
}

/// Gem-Inhalt ersetzen und an alle Server mit diesem Gem weitergeben. Liefert (Server, fehlgeschlagen).
pub(crate) async fn save_template(s: &AppState, id: Uuid, mut t: Template, category: &str) -> ApiResult<(usize, usize)> {
    crate::prefetch::spawn_all(s);
    let icon = t.icon.take().filter(|i| crate::routes::design::icon_value(None, Some(i)).is_some());
    let data = serde_json::to_value(&t).map_err(anyhow::Error::from)?;
    let r = sqlx::query(
        "UPDATE templates SET name = $3, category = $4, data = $5, updated_at = now(),
                icon = CASE WHEN $6::text IS NOT NULL AND (icon IS NULL OR icon LIKE 'builtin:%') THEN $6 ELSE icon END
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&t.name)
    .bind(category)
    .bind(&data)
    .bind(&icon)
    .execute(&s.db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    // An alle Server mit diesem Gem weitergeben (parallel, Fehler einzelner Nodes melden statt abbrechen).
    let servers: Vec<(Uuid, Uuid)> = sqlx::query_as("SELECT id, node_id FROM servers WHERE template_id = $1").bind(id).fetch_all(&s.db).await?;
    // Höchstens 16 gleichzeitig, je 15 s; ausgefallene Nodes sofort als fehlgeschlagen zählen.
    use futures_util::StreamExt;
    let body = json!({ "template": data });
    let failed = futures_util::stream::iter(servers.iter().copied())
        .map(|(sid, nid)| {
            let body = &body;
            async move {
                if s.node_down(nid) {
                    return false;
                }
                let Ok(node) = s.node(nid).await else { return false };
                matches!(tokio::time::timeout(Duration::from_secs(15), node.patch(&format!("/api/servers/{sid}"), body)).await, Ok(Ok(_)))
            }
        })
        .buffer_unordered(16)
        .filter(|ok| std::future::ready(!ok))
        .count()
        .await;
    Ok((servers.len(), failed))
}

async fn delete_template(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM templates WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Benutzer ----------------

#[derive(Deserialize)]
pub(crate) struct UserReq {
    pub(crate) username: String,
    pub(crate) email: String,
    /// Ohne Angabe wird ein zufälliges Passwort gesetzt (Login dann per Login-Link).
    #[serde(default)]
    pub(crate) password: Option<String>,
    #[serde(default)]
    pub(crate) is_admin: bool,
    /// Kundennummer o. Ä. aus dem Shop/der Webseite.
    #[serde(default)]
    pub(crate) external_id: Option<String>,
}

fn valid_external_id(id: &Option<String>) -> ApiResult<()> {
    if id.as_ref().is_some_and(|e| e.is_empty() || e.len() > 128 || e.contains(['\n', '\r', '\0'])) {
        return Err(bad("external_id: 1–128 Zeichen"));
    }
    Ok(())
}

pub(crate) fn validate_username(name: &str) -> ApiResult<()> {
    if !(3..=32).contains(&name.len()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(bad("Benutzername: 3–32 Zeichen, nur Buchstaben, Zahlen, . _ -"));
    }
    Ok(())
}

/// API-Schlüssel verwalten nur Kunden – nie Administratoren (sonst könnte ein abgeflossener
/// Shop-Schlüssel sich dauerhaften Admin-Zugang verschaffen).
pub fn is_api_key(user: &crate::auth::CurrentUser) -> bool {
    user.username.starts_with("api:")
}

async fn target_is_admin(s: &AppState, id: Uuid) -> ApiResult<bool> {
    let row: Option<(bool,)> = sqlx::query_as("SELECT is_admin FROM users WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    Ok(row.ok_or(ApiError::NotFound)?.0)
}

pub(crate) async fn create_user(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<UserReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    if req.is_admin && is_api_key(&admin) {
        return Err(ApiError::Denied("Administratoren können nicht per API-Schlüssel angelegt werden".into()));
    }
    validate_username(&req.username)?;
    if !req.email.contains('@') || req.email.len() > 255 {
        return Err(bad("ungültige E-Mail"));
    }
    valid_external_id(&req.external_id)?;
    let pw = match req.password {
        Some(pw) => {
            validate_password(&pw)?;
            pw
        }
        None => crate::crypto::random_token(24),
    };
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, tenant_id, email, username, password_hash, is_admin, external_id) VALUES ($1, $2, $3, $4, $5, $6, $7)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(req.email.trim().to_lowercase())
        .bind(&req.username)
        .bind(hash)
        .bind(req.is_admin)
        .bind(&req.external_id)
        .execute(&s.db)
        .await?;
    crate::webhooks::emit(&s, "user.created", json!({ "user_id": id, "username": req.username, "external_id": req.external_id })).await;
    s.audit(Some(admin.id), None, "user.create", json!({ "user": id, "username": req.username })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

#[derive(Deserialize)]
struct ExternalFilter {
    external_id: Option<String>,
}

async fn list_users(AdminUser(_): AdminUser, State(s): State<AppState>, Query(f): Query<ExternalFilter>) -> ApiResult<Json<Value>> {
    let rows: Vec<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.email, u.is_admin, u.disabled, u.last_login_at, (SELECT count(*) FROM servers v WHERE v.owner_id = u.id), u.external_id, u.totp_enabled
         FROM users u WHERE u.tenant_id = $1 AND ($2::text IS NULL OR u.external_id = $2) ORDER BY u.username",
    )
    .bind(s.tenant_id)
    .bind(&f.external_id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!(rows.into_iter().map(user_json).collect::<Vec<_>>())))
}

fn user_json((id, username, email, is_admin, disabled, last, servers, external_id, two_factor): UserRow) -> Value {
    json!({"id": id, "username": username, "email": email, "is_admin": is_admin, "disabled": disabled, "last_login_at": last, "servers": servers, "external_id": external_id, "two_factor": two_factor})
}

async fn get_user(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.email, u.is_admin, u.disabled, u.last_login_at, (SELECT count(*) FROM servers v WHERE v.owner_id = u.id), u.external_id, u.totp_enabled
         FROM users u WHERE u.id = $1 AND u.tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    Ok(Json(user_json(row.ok_or(ApiError::NotFound)?)))
}

#[derive(Deserialize)]
struct DeleteUserQ {
    /// true = auch alle Server des Benutzers löschen (inkl. Backups, Datenbanken)
    #[serde(default)]
    with_servers: bool,
}

async fn delete_user(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<DeleteUserQ>) -> ApiResult<StatusCode> {
    if id == admin.id {
        return Err(bad("Du kannst dich nicht selbst löschen"));
    }
    if is_api_key(&admin) && target_is_admin(&s, id).await? {
        return Err(ApiError::Denied("Administratoren können nicht per API-Schlüssel gelöscht werden".into()));
    }
    let exists: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    exists.ok_or(ApiError::NotFound)?;
    let owned: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers WHERE owner_id = $1").bind(id).fetch_all(&s.db).await?;
    if !owned.is_empty() && !q.with_servers {
        return Err(ApiError::Conflict(format!("Benutzer besitzt noch {} Server", owned.len())));
    }
    // DSGVO-Löschung: endgültig, auch was im Papierkorb liegt.
    crate::routes::trash::purge_owned(&s, id).await?;
    for (sid,) in owned {
        let ext = remove_server(&s, sid).await?;
        s.audit(Some(admin.id), None, "server.delete", json!({ "server": sid, "with_user": id })).await;
        crate::webhooks::emit(&s, "server.deleted", json!({ "server_id": sid, "external_id": ext })).await;
    }
    // DSGVO: Personenbezug aus dem Protokoll entfernen, dann das Konto selbst.
    crate::routes::privacy::forget_user(&s, id).await?;
    let r = sqlx::query("DELETE FROM users WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "user.delete", json!({ "user": id })).await;
    crate::webhooks::emit(&s, "user.deleted", json!({ "user_id": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UserPatch {
    disabled: Option<bool>,
    is_admin: Option<bool>,
    password: Option<String>,
    /// Zwei-Faktor-Anmeldung zurücksetzen (Handy verloren).
    #[serde(default)]
    reset_2fa: bool,
    /// E-Mail mit Link zum Passwort-Setzen schicken.
    #[serde(default)]
    send_password_link: bool,
}

async fn update_user(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(p): Json<UserPatch>) -> ApiResult<StatusCode> {
    if id == admin.id && (p.disabled == Some(true) || p.is_admin == Some(false)) {
        return Err(bad("Du kannst dich nicht selbst sperren oder herabstufen"));
    }
    if is_api_key(&admin) && (p.is_admin.is_some() || target_is_admin(&s, id).await?) {
        return Err(ApiError::Denied("Administratoren können nicht per API-Schlüssel geändert werden".into()));
    }
    // Vor jeder Änderung prüfen (sonst würde der Rest der Anfrage schon gespeichert).
    if p.reset_2fa && is_api_key(&admin) {
        return Err(ApiError::Denied("2FA lässt sich nicht per API-Schlüssel zurücksetzen".into()));
    }
    let hash = match p.password {
        Some(pw) => {
            validate_password(&pw)?;
            Some(tokio::task::spawn_blocking(move || hash_password(&pw)).await.map_err(anyhow::Error::from)??)
        }
        None => None,
    };
    let r = sqlx::query(
        "UPDATE users SET disabled = COALESCE($3, disabled), is_admin = COALESCE($4, is_admin), password_hash = COALESCE($5, password_hash)
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(p.disabled)
    .bind(p.is_admin)
    .bind(hash.as_ref())
    .execute(&s.db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    if p.reset_2fa {
        sqlx::query("UPDATE users SET totp_enabled = false, totp_secret_enc = NULL, totp_recovery = '{}' WHERE id = $1").bind(id).execute(&s.db).await?;
        // Handy verloren → evtl. auch Sitzungen in falschen Händen: überall abmelden.
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&s.db).await?;
    }
    if p.send_password_link {
        let (username, email): (String, String) = sqlx::query_as("SELECT username, email FROM users WHERE id = $1").bind(id).fetch_one(&s.db).await?;
        if crate::mail::config(&s).await.is_none() || email.is_empty() {
            return Err(bad("E-Mail-Versand ist nicht eingerichtet oder der Benutzer hat keine E-Mail-Adresse"));
        }
        crate::account::send_reset(&s, id, &username, &email, true).await?;
    }
    if p.disabled == Some(true) || hash.is_some() {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&s.db).await?;
    }
    s.audit(Some(admin.id), None, "user.update", json!({ "user": id, "reset_2fa": p.reset_2fa })).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Server ----------------

#[derive(Deserialize)]
struct ServerFilter {
    external_id: Option<String>,
    owner_id: Option<Uuid>,
}

async fn list_servers(AdminUser(_): AdminUser, State(s): State<AppState>, Query(f): Query<ServerFilter>) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<ServerListRow> = sqlx::query_as(
        "SELECT v.id, v.name, u.username, n.name, v.image, v.memory_mb, v.suspended,
                (SELECT a.ip || ':' || a.port FROM allocations a WHERE a.server_id = v.id AND a.is_primary LIMIT 1),
                v.external_id, v.owner_id, v.cpu_percent, v.disk_mb, v.cpu_class, v.template_id, t.icon, ARRAY[v.backup_limit::bigint, v.database_limit::bigint, v.backup_size_mb]
         FROM servers v JOIN users u ON u.id = v.owner_id JOIN nodes n ON n.id = v.node_id LEFT JOIN templates t ON t.id = v.template_id
         WHERE v.tenant_id = $1 AND ($2::text IS NULL OR v.external_id = $2) AND ($3::uuid IS NULL OR v.owner_id = $3)
         ORDER BY v.created_at DESC",
    )
    .bind(s.tenant_id)
    .bind(&f.external_id)
    .bind(f.owner_id)
    .fetch_all(&s.db)
    .await?;
    // Aufteilen: Hauptserver, erlaubte Unterserver und Summe der Unterserver (RAM, CPU, Speicher, Backups, Datenbanken, Anzahl).
    let split: Vec<(Uuid, Option<Uuid>, i32, Vec<i64>)> = sqlx::query_as(
        "SELECT v.id, v.parent_id, v.split_limit,
                ARRAY[COALESCE(sum(c.memory_mb), 0), COALESCE(sum(c.cpu_percent), 0), COALESCE(sum(c.disk_mb), 0), COALESCE(sum(c.backup_limit), 0), COALESCE(sum(c.database_limit), 0), count(c.id)]::bigint[]
         FROM servers v LEFT JOIN servers c ON c.parent_id = v.id WHERE v.tenant_id = $1 GROUP BY v.id, v.parent_id, v.split_limit",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let split: HashMap<Uuid, (Option<Uuid>, i32, Vec<i64>)> = split.into_iter().map(|(id, p, l, k)| (id, (p, l, k))).collect();
    // Gebuchte Zusatzports je Server (ohne Haupt- und Spiel-Ports).
    let booked: HashMap<Uuid, i64> = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT a.server_id, count(*) FROM allocations a JOIN servers v ON v.id = a.server_id WHERE v.tenant_id = $1 AND NOT a.is_primary AND a.var IS NULL GROUP BY a.server_id",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, owner, node, image, mem, suspended, addr, external_id, owner_id, cpu, disk, cpu_class, tpl_id, icon, extra)| {
                let mut v = json!({"id": id, "name": name, "owner": owner, "owner_id": owner_id, "node": node, "image": image, "memory_mb": mem, "cpu_percent": cpu, "disk_mb": disk, "backup_limit": extra.first(), "database_limit": extra.get(1), "backup_size_mb": extra.get(2), "suspended": suspended, "address": addr, "external_id": external_id, "cpu_class": cpu_class, "template_icon": crate::routes::design::icon_value(tpl_id, icon.as_deref())});
                v["additional_ports"] = json!(booked.get(&id).copied().unwrap_or(0));
                if let Some((parent, limit, k)) = split.get(&id) {
                    v["parent_id"] = json!(parent);
                    v["split_limit"] = json!(limit);
                    if k.get(5).copied().unwrap_or(0) > 0 {
                        let add = |own: i64, i: usize| own + k.get(i).copied().unwrap_or(0);
                        // Gesamtpaket wie gebucht (Hauptserver + Unterserver) – so wird es auch geändert.
                        v["package"] = json!({
                            "memory_mb": add(mem, 0), "cpu_percent": if cpu == 0 { 0 } else { add(cpu as i64, 1) }, "disk_mb": if disk == 0 { 0 } else { add(disk, 2) },
                            "backup_limit": add(extra.first().copied().unwrap_or(0), 3), "database_limit": add(extra.get(1).copied().unwrap_or(0), 4), "children": k[5],
                        });
                    }
                }
                v
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(crate) struct CreateServerReq {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    /// Besitzer: Panel-ID oder Kundennummer aus dem Shop.
    #[serde(default)]
    pub(crate) owner_id: Option<Uuid>,
    #[serde(default)]
    pub(crate) owner_external_id: Option<String>,
    /// Bestell-/Vertragsnummer aus dem Shop.
    #[serde(default)]
    pub(crate) external_id: Option<String>,
    pub(crate) template_id: Uuid,
    /// Ohne Angabe wählt das Panel den Node mit dem meisten freien RAM.
    #[serde(default)]
    pub(crate) node_id: Option<Uuid>,
    #[serde(default)]
    pub(crate) image: Option<String>,
    pub(crate) memory_mb: i64,
    #[serde(default)]
    pub(crate) cpu_percent: i32,
    #[serde(default)]
    pub(crate) disk_mb: i64,
    #[serde(default)]
    pub(crate) env: BTreeMap<String, String>,
    /// Zusätzliche Ports neben dem Hauptport (z. B. Query/RCON).
    #[serde(default)]
    pub(crate) additional_ports: i64,
    /// Gebuchte CPU-Klasse (`standard`, `performance`, `highend`); ohne Angabe beliebig.
    /// Bei abgeschalteten CPU-Klassen wird sie ignoriert.
    #[serde(default)]
    pub(crate) cpu_class: Option<String>,
    /// Anzahl Backups (Standard 3) und Datenbanken (Standard 1) im Paket.
    #[serde(default)]
    pub(crate) backup_limit: Option<i32>,
    #[serde(default)]
    pub(crate) database_limit: Option<i32>,
    /// Gesamtgröße aller Backups in MB (0 = unbegrenzt, Standard).
    #[serde(default)]
    pub(crate) backup_size_mb: Option<i64>,
    /// Umzug aus einem anderen Panel: nicht installieren, Dateien kommen per Archiv.
    #[serde(default)]
    pub(crate) migrated: bool,
    /// Wie viele Unterserver der Kunde selbst abteilen darf (0 = Aufteilen aus).
    #[serde(default)]
    pub(crate) split_limit: Option<i32>,
}

fn valid_split(v: Option<i32>) -> ApiResult<()> {
    if v.is_some_and(|v| !(0..=50).contains(&v)) {
        return Err(bad("Unterserver: 0–50"));
    }
    Ok(())
}

fn valid_size(v: Option<i64>) -> ApiResult<()> {
    if v.is_some_and(|v| !(0..=100_000_000).contains(&v)) {
        return Err(bad("Backup-Speicher: 0–100000000 MB (0 = unbegrenzt)"));
    }
    Ok(())
}

fn valid_extra_limit(v: Option<i32>, what: &str) -> ApiResult<()> {
    if v.is_some_and(|v| !(0..=1000).contains(&v)) {
        return Err(bad(format!("{what}: 0–1000")));
    }
    Ok(())
}

pub(crate) async fn create_server(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(req): Json<CreateServerReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    if req.name.trim().is_empty() || req.name.len() > 100 {
        return Err(bad("Name: 1–100 Zeichen"));
    }
    if req.memory_mb < 128 || req.cpu_percent < 0 || req.disk_mb < 0 || !(0..=20).contains(&req.additional_ports) {
        return Err(bad("ungültige Limits (RAM mind. 128 MB, max. 20 Zusatzports)"));
    }
    crate::routes::cpu::check_cpu(&s, req.cpu_percent).await?;
    valid_external_id(&req.external_id)?;
    valid_extra_limit(req.backup_limit, "Backups")?;
    valid_extra_limit(req.database_limit, "Datenbanken")?;
    valid_size(req.backup_size_mb)?;
    valid_split(req.split_limit)?;
    let owner: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE tenant_id = $1 AND (id = $2 OR ($2 IS NULL AND external_id = $3))")
        .bind(s.tenant_id)
        .bind(req.owner_id)
        .bind(&req.owner_external_id)
        .fetch_optional(&s.db)
        .await?;
    let owner_id = owner.ok_or_else(|| bad("Besitzer existiert nicht (owner_id oder owner_external_id angeben)"))?.0;
    if let Some(ext) = req.external_id.as_deref() {
        let trashed: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE tenant_id = $1 AND external_id = $2 AND deleted_at IS NOT NULL").bind(s.tenant_id).bind(ext).fetch_optional(&s.db).await?;
        if let Some((tid,)) = trashed {
            return Err(ApiError::Conflict(format!("Ein Server mit dieser externen ID ({tid}) liegt im Papierkorb – bitte wiederherstellen oder endgültig löschen")));
        }
    }
    let (tpl_data,): (Value,) = sqlx::query_as("SELECT data FROM templates WHERE id = $1 AND tenant_id = $2")
        .bind(req.template_id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or_else(|| bad("Gem existiert nicht"))?;
    let template: Template = serde_json::from_value(tpl_data.clone()).map_err(anyhow::Error::from)?;
    let mut env = validate_variables(&template, &crate::routes::with_generated_passwords(&template, &req.env), true)?;
    let image = match req.image {
        Some(img) if template.images.iter().any(|i| i.image == img) => img,
        Some(_) => return Err(bad("Image gehört nicht zum Gem")),
        // Ohne Angabe: die zur Spielversion empfohlene Laufzeit (z. B. Java 25 für Minecraft 26.x), sonst das erste Image.
        None => template
            .effective_compat()
            .and_then(|c| template.check_compat(&crate::routes::servers::current_value(&template, &json!(env), &c.variable)))
            .and_then(|c| c.recommended)
            .or_else(|| template.images.first().map(|i| i.image.clone()))
            .ok_or_else(|| bad("Gem ohne Image"))?,
    };
    // Port-Variablen (Query, RCON, Reliable …) bekommen je einen eigenen Port direkt nach dem Hauptport.
    let port_vars: Vec<String> = template
        .port_vars()
        .iter()
        .filter(|v| !env.get(&v.env).unwrap_or(&v.default).trim().is_empty())
        .map(|v| v.env.clone())
        .collect();
    let ports_needed = 1 + port_vars.len() as i64 + req.additional_ports;

    let cpu_cfg = crate::routes::cpu::settings(&s).await?;
    let cpu_class = if cpu_cfg.enabled { crate::routes::cpu::parse_class(req.cpu_class.as_deref())? } else { None };
    // Knappe Port-Vorräte sofort nachfüllen (statt auf den Hintergrundlauf zu warten).
    crate::routes::ports::ensure_for(&s, ports_needed).await;
    let node_id = match req.node_id {
        Some(id) => id,
        None => {
            let placement = crate::routes::capacity::settings(&s).await?;
            crate::routes::cpu::pick_node(&s, req.memory_mb, req.cpu_percent as i64, ports_needed, cpu_class, &cpu_cfg, &placement).await?
        }
    };
    let node = s.node(node_id).await?;
    let blocked = crate::routes::ports::blocked_ports(&s, node_id).await;

    let sleep_set = crate::routes::sleep::settings(&s).await;
    let id = Uuid::new_v4();
    // Kurze Transaktion (Sperre, Zählen, Anlegen, Ports): Die Node wird erst danach gefragt,
    // damit parallele Bestellungen nicht minutenlang Datenbank-Verbindungen und die Sperre halten.
    let mut tx = s.db.begin().await?;
    sqlx::query(
        "INSERT INTO servers (id, tenant_id, owner_id, node_id, template_id, name, description, image, env, memory_mb, cpu_percent, disk_mb, external_id, cpu_class, backup_limit, database_limit, backup_size_mb, split_limit)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(owner_id)
    .bind(node_id)
    .bind(req.template_id)
    .bind(req.name.trim())
    .bind(&req.description)
    .bind(&image)
    .bind(json!(env))
    .bind(req.memory_mb)
    .bind(req.cpu_percent)
    .bind(req.disk_mb)
    .bind(&req.external_id)
    .bind(cpu_class)
    .bind(req.backup_limit.unwrap_or(3))
    .bind(req.database_limit.unwrap_or(1))
    .bind(req.backup_size_mb.unwrap_or(0))
    .bind(req.split_limit.unwrap_or(0))
    .execute(&mut *tx)
    .await?;
    // Freie Ports sperren und zuweisen (SKIP LOCKED: parallele Bestellungen blockieren sich nicht).
    let ports = crate::routes::ports::pick_free(&mut tx, id, node_id, ports_needed, None, &blocked).await?;
    if (ports.len() as i64) < ports_needed {
        return Err(ApiError::Conflict("Nicht genug freie Ports auf dem Node".into()));
    }
    for (i, (aid, _, _)) in ports.iter().enumerate() {
        sqlx::query("UPDATE allocations SET server_id = $1, is_primary = $2 WHERE id = $3").bind(id).bind(i == 0).bind(aid).execute(&mut *tx).await?;
    }
    if !port_vars.is_empty() {
        for (i, var) in port_vars.iter().enumerate() {
            env.insert(var.clone(), ports[1 + i].2.to_string());
            sqlx::query("UPDATE allocations SET var = $2 WHERE id = $1").bind(ports[1 + i].0).bind(var).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(id).bind(json!(env)).execute(&mut *tx).await?;
    }
    let (_, ip, port) = &ports[0];
    let body = json!({
        "id": id,
        "name": req.name.trim(),
        "template": tpl_data,
        "image": image,
        "env": env,
        "limits": { "memory_mb": req.memory_mb, "cpu_percent": req.cpu_percent, "disk_mb": req.disk_mb },
        "allocation": { "ip": ip, "port": port, "additional_ports": ports[1..].iter().map(|p| p.2).collect::<Vec<_>>() },
        "install": !req.migrated,
        "installed": req.migrated,
        "sleep": crate::routes::sleep::node_spec(sleep_set, Some(&template), None, *port),
    });
    tx.commit().await?;
    // Lehnt der Node ab oder antwortet nicht, den Eintrag wieder entfernen (Ports werden frei).
    let created = match tokio::time::timeout(std::time::Duration::from_secs(30), node.post("/api/servers", &body)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(ApiError::Node("Node antwortet nicht".into())),
    };
    if let Err(e) = created {
        let _ = sqlx::query("DELETE FROM servers_all WHERE id = $1").bind(id).execute(&s.db).await;
        // Falls der Node ihn doch angelegt hat (Zeitüberschreitung), dort auch entfernen.
        let _ = node.delete(&format!("/api/servers/{id}")).await;
        return Err(e);
    }
    s.audit(Some(admin.id), Some(id), "server.create", json!({ "name": req.name, "node": node_id })).await;
    s.server_states.lock().unwrap().insert(id, ("offline".into(), false));
    crate::webhooks::emit(&s, "server.created", json!({ "server_id": id, "external_id": req.external_id, "owner_id": owner_id, "address": format!("{ip}:{port}") })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "node_id": node_id, "address": format!("{ip}:{port}"), "cpu_class": cpu_class }))))
}

#[derive(Deserialize)]
struct ServerPatch {
    name: Option<String>,
    description: Option<String>,
    memory_mb: Option<i64>,
    cpu_percent: Option<i32>,
    disk_mb: Option<i64>,
    /// Image (z. B. Java-Version) aus der Liste der Vorlage – wirkt beim nächsten Start.
    image: Option<String>,
    backup_limit: Option<i32>,
    database_limit: Option<i32>,
    backup_size_mb: Option<i64>,
    split_limit: Option<i32>,
    /// Gebuchte Zusatzports (ohne die Ports, die das Spiel selbst braucht).
    additional_ports: Option<i64>,
    /// CPU-Klasse wechseln (`standard` | `performance` | `highend`; leer/`any` = unverändert).
    /// Liegt der Server auf einem Node einer anderen Klasse, zieht er mit dem neuen Paket um.
    cpu_class: Option<String>,
    /// Kennung im Shop, z. B. `whmcs-service-123` (leer = keine). Damit findet z. B. das
    /// WHMCS-Modul den Server eines bestehenden Dienstes – nötig nach einem Umzug von Pterodactyl.
    external_id: Option<String>,
}

/// Externe ID eines Servers setzen oder entfernen (leer). Server im Papierkorb geben sie frei.
async fn set_server_external_id(s: &AppState, id: Uuid, ext: &str) -> ApiResult<()> {
    let ext = ext.trim();
    let ext = (!ext.is_empty()).then(|| ext.to_string());
    valid_external_id(&ext)?;
    if let Some(e) = &ext {
        let taken: Option<(String,)> = sqlx::query_as("SELECT name FROM servers WHERE tenant_id = $1 AND external_id = $2 AND id <> $3").bind(s.tenant_id).bind(e).bind(id).fetch_optional(&s.db).await?;
        if let Some((other,)) = taken {
            return Err(ApiError::Conflict(format!("Die externe ID „{e}“ hat schon der Server „{other}“")));
        }
        sqlx::query("UPDATE servers_all SET external_id = NULL WHERE tenant_id = $1 AND external_id = $2 AND deleted_at IS NOT NULL").bind(s.tenant_id).bind(e).execute(&s.db).await?;
    }
    sqlx::query("UPDATE servers SET external_id = $3 WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).bind(&ext).execute(&s.db).await?;
    Ok(())
}

/// Name/Beschreibung und Ressourcen ändern (Up-/Downgrade). Bei laufenden Servern wirken neue
/// Grenzen für RAM, CPU und Plattenplatz sofort – ohne Neustart.
async fn update_server(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(mut p): Json<ServerPatch>) -> ApiResult<Json<Value>> {
    valid_split(p.split_limit)?;
    // Aufgeteilte Server: Unterserver werden über den Hauptserver geändert, und beim Hauptserver
    // gelten die Werte als Gesamtpaket (wie gebucht) – der Hauptserver bekommt den Rest.
    let (parent_id, split_limit): (Option<Uuid>, i32) =
        sqlx::query_as("SELECT parent_id, split_limit FROM servers WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?.ok_or(ApiError::NotFound)?;
    if let Some(ext) = p.external_id.take() {
        set_server_external_id(&s, id, &ext).await?;
    }
    let touches_limits = p.memory_mb.is_some() || p.cpu_percent.is_some() || p.disk_mb.is_some() || p.backup_limit.is_some() || p.database_limit.is_some();
    if parent_id.is_some() && touches_limits {
        return Err(ApiError::Conflict("Das ist ein Unterserver – Ressourcen bitte am Hauptserver ändern (Gesamtpaket)".into()));
    }
    let kids = crate::routes::split::children_sum(&s, id).await?;
    if let Some(k) = &kids {
        let rest = |total: i64, used: i64, what: &str| -> ApiResult<i64> {
            if total - used < 0 {
                return Err(ApiError::Conflict(format!("{what}: Die Unterserver nutzen schon {used} – Paket nicht kleiner möglich, erst Unterserver verkleinern")));
            }
            Ok(total - used)
        };
        if let Some(t) = p.memory_mb {
            let r = rest(t, k.memory_mb, "RAM (MB)")?;
            if r < 128 {
                return Err(ApiError::Conflict(format!("RAM: Die Unterserver nutzen schon {} MB – dem Hauptserver blieben nur {r} MB", k.memory_mb)));
            }
            p.memory_mb = Some(r);
        }
        if let Some(t) = p.cpu_percent.filter(|t| *t > 0) {
            p.cpu_percent = Some(rest(t as i64, k.cpu_percent as i64, "CPU (%)")?.max(1) as i32);
        }
        if let Some(t) = p.disk_mb.filter(|t| *t > 0) {
            p.disk_mb = Some(rest(t, k.disk_mb, "Speicher (MB)")?.max(1));
        }
        if let Some(t) = p.backup_limit {
            p.backup_limit = Some(rest(t as i64, k.backup_limit as i64, "Backups")? as i32);
        }
        if let Some(t) = p.database_limit {
            p.database_limit = Some(rest(t as i64, k.database_limit as i64, "Datenbanken")? as i32);
        }
    }
    if let Some(limit) = p.split_limit {
        let have = crate::routes::split::children_count(&s, id).await?;
        if parent_id.is_some() && limit > 0 {
            return Err(bad("Ein Unterserver kann nicht weiter aufgeteilt werden"));
        }
        if (limit as i64) < have {
            return Err(ApiError::Conflict(format!("Der Server hat schon {have} Unterserver")));
        }
        sqlx::query("UPDATE servers SET split_limit = $2 WHERE id = $1").bind(id).bind(limit).execute(&s.db).await?;
    }
    let _ = split_limit;
    type Cur = (Uuid, String, String, i64, i32, i64);
    let cur: Cur = sqlx::query_as("SELECT node_id, name, description, memory_mb, cpu_percent, disk_mb FROM servers WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let (node_id, old_name, old_desc, old_mem, old_cpu, old_disk) = cur;
    let name = p.name.map(|n| n.trim().to_string()).unwrap_or(old_name);
    let description = p.description.unwrap_or(old_desc);
    let (memory_mb, cpu_percent, disk_mb) = (p.memory_mb.unwrap_or(old_mem), p.cpu_percent.unwrap_or(old_cpu), p.disk_mb.unwrap_or(old_disk));
    if name.is_empty() || name.len() > 64 || description.len() > 500 {
        return Err(bad("Name 1–64 Zeichen, Beschreibung höchstens 500 Zeichen"));
    }
    if p.cpu_percent == Some(0) && old_cpu != 0 {
        crate::routes::cpu::check_cpu(&s, 0).await?;
    }
    if !(128..=4_194_304).contains(&memory_mb) || !(0..=100_000).contains(&cpu_percent) || !(0..=1_000_000_000).contains(&disk_mb) {
        return Err(bad("RAM ab 128 MB, CPU 0–100000 %, Speicher ≥ 0 MB (0 = unbegrenzt)"));
    }
    valid_extra_limit(p.backup_limit, "Backups")?;
    valid_extra_limit(p.database_limit, "Datenbanken")?;
    valid_size(p.backup_size_mb)?;
    if p.additional_ports.is_some_and(|n| !(0..=20).contains(&n)) {
        return Err(bad("Zusätzliche Ports: 0–20"));
    }
    // CPU-Klasse wechseln: Ziel-Node mit dem neuen Paket suchen (None = bleibt auf diesem Node).
    // Gleiche Klasse wie gebucht (Shop schickt sie bei jedem Paketwechsel mit) → nichts umstellen.
    let (booked,): (Option<String>,) = sqlx::query_as("SELECT cpu_class FROM servers WHERE id = $1").bind(id).fetch_one(&s.db).await?;
    let new_class = crate::routes::cpu::parse_class(p.cpu_class.as_deref())?.filter(|c| booked.as_deref() != Some(*c));
    let mut moving: Option<(Uuid, &'static str)> = None;
    if let Some(c) = new_class {
        if crate::routes::cpu::settings(&s).await?.enabled {
            let row: crate::routes::servers::ServerRow = sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(id).fetch_one(&s.db).await?;
            let limits = crate::routes::transfer::NewLimits { memory_mb, cpu_percent, disk_mb };
            if let Some(target) = crate::routes::transfer::pick_for_class(&s, &row, c, Some(limits)).await? {
                if parent_id.is_some() {
                    return Err(ApiError::Conflict("Das ist ein Unterserver – die CPU-Klasse bitte am Hauptserver ändern".into()));
                }
                if kids.is_some() {
                    return Err(ApiError::Conflict("Der Server ist aufgeteilt – mit Unterservern ist kein Wechsel der CPU-Klasse möglich (Umzug auf einen anderen Node)".into()));
                }
                moving = Some((target, c));
            }
        }
    }
    // Mehr RAM nur, wenn der Node ihn noch hat (inkl. erlaubter Überbuchung) – beim Umzug prüft das der Ziel-Node.
    if memory_mb > old_mem && moving.is_none() {
        let (free,): (i64,) = sqlx::query_as(
            "SELECT n.memory_mb * n.overbook_percent / 100 - COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id AND v.id <> $2), 0)::BIGINT FROM nodes n WHERE n.id = $1",
        )
        .bind(node_id)
        .bind(id)
        .fetch_one(&s.db)
        .await?;
        if memory_mb > free {
            return Err(ApiError::Conflict(format!("Der Node hat nur noch {free} MB RAM frei")));
        }
    }
    // Mehr CPU nur, wenn auf dem Node noch CPU unvergeben ist (Kernzahl bekannt).
    let cpu_need = |c: i32| if c > 0 { c as i64 } else { 100 };
    if cpu_need(cpu_percent) > cpu_need(old_cpu) && moving.is_none() {
        let placement = crate::routes::capacity::settings(&s).await?;
        let (cap, other): (i64, i64) = sqlx::query_as(
            "SELECT n.cpu_cores::BIGINT * $3, COALESCE((SELECT sum(CASE WHEN v.cpu_percent > 0 THEN v.cpu_percent ELSE 100 END) FROM servers v WHERE v.node_id = n.id AND v.id <> $2), 0)::BIGINT FROM nodes n WHERE n.id = $1",
        )
        .bind(node_id)
        .bind(id)
        .bind(placement.cpu_max_percent as i64)
        .fetch_one(&s.db)
        .await?;
        if cap > 0 && other + cpu_need(cpu_percent) > cap {
            return Err(ApiError::Conflict(format!("Auf dem Node sind nur noch {} % CPU frei", (cap - other).max(0))));
        }
    }
    // Image nur aus der Liste der Vorlage (z. B. andere Java-Version).
    if let Some(img) = &p.image {
        let (data,): (Option<Value>,) = sqlx::query_as("SELECT t.data FROM servers v LEFT JOIN templates t ON t.id = v.template_id WHERE v.id = $1").bind(id).fetch_one(&s.db).await?;
        let ok = data.and_then(|d| serde_json::from_value::<Template>(d).ok()).is_some_and(|t| t.images.iter().any(|i| &i.image == img));
        if !ok {
            return Err(bad("Dieses Image gehört nicht zum Gem des Servers"));
        }
    }
    // Wechsel in eine andere CPU-Klasse: Umzug starten, RAM/CPU/Platte und Klasse gelten ab dem
    // Umschalten auf den neuen Node. Name, Image und Zusatzwerte werden gleich gespeichert.
    if let Some((target, class)) = moving {
        if let Some(img) = &p.image {
            sqlx::query("UPDATE servers SET image = $2 WHERE id = $1").bind(id).bind(img).execute(&s.db).await?;
        }
        sqlx::query("UPDATE servers SET name = $2, description = $3, backup_limit = COALESCE($4, backup_limit), database_limit = COALESCE($5, database_limit), backup_size_mb = COALESCE($6, backup_size_mb) WHERE id = $1")
            .bind(id)
            .bind(&name)
            .bind(&description)
            .bind(p.backup_limit)
            .bind(p.database_limit)
            .bind(p.backup_size_mb)
            .execute(&s.db)
            .await?;
        if let Some(n) = p.additional_ports {
            crate::routes::ports::set_booked_ports(&s, id, n).await?;
        }
        let row: crate::routes::servers::ServerRow = sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(id).fetch_one(&s.db).await?;
        let limits = crate::routes::transfer::NewLimits { memory_mb, cpu_percent, disk_mb };
        let (from, to) = crate::routes::transfer::begin(&s, row, target, Some(class), Some(limits), admin.id).await?;
        let changes = json!({ "memory_mb": [old_mem, memory_mb], "cpu_percent": [old_cpu, cpu_percent], "disk_mb": [old_disk, disk_mb], "cpu_class": class, "transfer": { "from": from, "to": to } });
        s.audit(Some(admin.id), Some(id), "server.update", changes).await;
        return Ok(Json(json!({
            "id": id, "name": name, "cpu_class": class,
            "limits": { "memory_mb": memory_mb, "cpu_percent": cpu_percent, "disk_mb": disk_mb },
            "transfer": { "from": from, "to": to, "state": "running", "status_url": format!("/api/admin/servers/{id}/transfer") },
        })));
    }
    // Erst der Node (wirkt sofort), dann die Datenbank – schlägt der Node fehl, bleibt alles beim Alten.
    let mut node_patch = json!({ "name": name, "limits": { "memory_mb": memory_mb, "cpu_percent": cpu_percent, "disk_mb": disk_mb } });
    if let Some(img) = &p.image {
        node_patch["image"] = json!(img);
    }
    s.node(node_id).await?.patch(&format!("/api/servers/{id}"), &node_patch).await?;
    if let Some(img) = &p.image {
        sqlx::query("UPDATE servers SET image = $2 WHERE id = $1").bind(id).bind(img).execute(&s.db).await?;
    }
    sqlx::query("UPDATE servers SET name = $3, description = $4, memory_mb = $5, cpu_percent = $6, disk_mb = $7 WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .bind(&name)
        .bind(&description)
        .bind(memory_mb)
        .bind(cpu_percent)
        .bind(disk_mb)
        .execute(&s.db)
        .await?;
    sqlx::query("UPDATE servers SET backup_limit = COALESCE($2, backup_limit), database_limit = COALESCE($3, database_limit), backup_size_mb = COALESCE($4, backup_size_mb) WHERE id = $1")
        .bind(id)
        .bind(p.backup_limit)
        .bind(p.database_limit)
        .bind(p.backup_size_mb)
        .execute(&s.db)
        .await?;
    // Backup-Speicher gilt für das ganze Paket – Unterserver bekommen dieselbe Grenze.
    if p.backup_size_mb.is_some() {
        sqlx::query("UPDATE servers_all SET backup_size_mb = $2 WHERE parent_id = $1").bind(id).bind(p.backup_size_mb).execute(&s.db).await?;
    }
    if let Some(n) = p.additional_ports {
        crate::routes::ports::set_booked_ports(&s, id, n).await?;
    }
    // Neue Klasse, aber der Node gehört schon dazu (oder Klassen sind aus): nur umbuchen.
    if let Some(c) = new_class {
        sqlx::query("UPDATE servers SET cpu_class = $2 WHERE id = $1").bind(id).bind(c).execute(&s.db).await?;
    }
    let changes = json!({ "memory_mb": [old_mem, memory_mb], "cpu_percent": [old_cpu, cpu_percent], "disk_mb": [old_disk, disk_mb], "backup_limit": p.backup_limit, "database_limit": p.database_limit, "backup_size_mb": p.backup_size_mb, "additional_ports": p.additional_ports, "cpu_class": new_class });
    s.audit(Some(admin.id), Some(id), "server.update", changes.clone()).await;
    let (bl, dl, bs): (i32, i32, i64) = sqlx::query_as("SELECT backup_limit, database_limit, backup_size_mb FROM servers WHERE id = $1").bind(id).fetch_one(&s.db).await?;
    let (cls,): (Option<String>,) = sqlx::query_as("SELECT cpu_class FROM servers WHERE id = $1").bind(id).fetch_one(&s.db).await?;
    Ok(Json(json!({ "id": id, "name": name, "cpu_class": cls, "limits": { "memory_mb": memory_mb, "cpu_percent": cpu_percent, "disk_mb": disk_mb, "backups": bl, "databases": dl, "backup_size_mb": bs } })))
}

#[derive(Deserialize)]
struct DeleteServerQ {
    /// true = sofort endgültig löschen statt in den Papierkorb
    #[serde(default)]
    purge: bool,
}

async fn delete_server(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<DeleteServerQ>) -> ApiResult<StatusCode> {
    let (external_id, trashed) = crate::routes::trash::delete_server(&s, id, Some(admin.id), q.purge).await?;
    s.audit(Some(admin.id), if trashed { Some(id) } else { None }, if trashed { "server.trash" } else { "server.delete" }, json!({ "server": id })).await;
    crate::webhooks::emit(&s, "server.deleted", json!({ "server_id": id, "external_id": external_id, "restorable": trashed })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Server vollständig entfernen: Container und Dateien auf dem Node, Datenbanken, Backups im
/// externen Speicher, Ports. Liefert die externe ID (für Webhooks).
pub async fn remove_server(s: &AppState, id: Uuid) -> ApiResult<Option<String>> {
    let s = s.clone();
    // servers_all: auch Server im Papierkorb.
    let (node_id, external_id): (Uuid, Option<String>) = sqlx::query_as("SELECT node_id, external_id FROM servers_all WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    // Zuerst als „wird endgültig gelöscht“ markieren: scheitert unten ein Schritt, bleibt der
    // Server im Papierkorb (für Kunden unsichtbar) und der Papierkorb-Worker versucht es stündlich
    // erneut – statt halb gelöscht als normaler Server weiterzuleben.
    sqlx::query("UPDATE servers_all SET deleted_at = COALESCE(deleted_at, now()), purge_pending = true WHERE id = $1").bind(id).execute(&s.db).await?;
    // Unterserver (aufgeteilter Server) gehen mit.
    let kids: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE parent_id = $1").bind(id).fetch_all(&s.db).await?;
    for (kid,) in kids {
        Box::pin(remove_server(&s, kid)).await?;
    }
    // Ist dies ein Unterserver, bekommt der Hauptserver die Ressourcen zurück (nach dem Löschen).
    let parent = crate::routes::split::parent_of(&s, id).await?;
    let node = s.node(node_id).await?;
    let path = format!("/api/servers/{id}");
    match node.get::<Value>(&path).await {
        Ok(info) => {
            if info.get("state").and_then(Value::as_str) != Some("offline") {
                node.post(&format!("{path}/power"), &json!({"action": "kill"})).await?;
                for _ in 0..40 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let st: Value = node.get(&path).await?;
                    if st.get("state").and_then(Value::as_str) == Some("offline") {
                        break;
                    }
                }
            }
            node.delete(&path).await?;
        }
        Err(ApiError::NotFound) => {} // auf dem Node schon weg
        Err(e) => return Err(e),
    }
    let mut problems = Vec::new();
    // Datenbanken des Servers auf den Datenbank-Servern entfernen (sonst blieben sie verwaist).
    if let Err(e) = crate::routes::databases::drop_all(&s, id).await {
        problems.push(e);
    }
    // Datenbank-Sicherungen aus den Backups (Panel und externer Speicher).
    if let Err(e) = crate::routes::dbdump::delete_for_server(&s, id).await {
        problems.push(e);
    }
    // Backups im externen Speicher mitlöschen – sonst lägen Kundendaten dort unbegrenzt weiter.
    let remote: Vec<(String,)> = sqlx::query_as("SELECT remote_key FROM backups WHERE server_id = $1 AND remote_key IS NOT NULL").bind(id).fetch_all(&s.db).await?;
    if !remote.is_empty() {
        if let Some(st) = crate::routes::storage::storage(&s).await {
            for (key,) in remote {
                if let Err(e) = st.s3.delete(&key).await {
                    tracing::warn!(server = %id, "Externes Backup {key} nicht gelöscht: {e:#}");
                    problems.push(format!("Backup im externen Speicher: {e:#}"));
                    break;
                }
            }
        }
    }
    if !problems.is_empty() {
        return Err(ApiError::Conflict(format!(
            "Server ist vom Node gelöscht, aber noch nicht überall – er bleibt im Papierkorb und wird stündlich erneut gelöscht: {}",
            problems.join("; ")
        )));
    }
    sqlx::query("DELETE FROM migration_items WHERE kind = 'server' AND local_id = $1").bind(id).execute(&s.db).await?;
    sqlx::query("DELETE FROM node_orphans WHERE server_id = $1").bind(id).execute(&s.db).await?;
    sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false WHERE server_id = $1").bind(id).execute(&s.db).await?;
    let gone = sqlx::query("DELETE FROM servers_all WHERE id = $1").bind(id).execute(&s.db).await?;
    // Nur wer den Server wirklich gelöscht hat, gibt zurück – sonst bekäme der Hauptserver bei
    // gleichzeitigen Löschaufrufen die Ressourcen mehrfach.
    if let (Some((pid, res)), 1) = (parent, gone.rows_affected()) {
        crate::routes::split::give_back(&s, pid, res).await?;
    }
    Ok(external_id)
}

#[derive(Deserialize)]
struct SuspendReq {
    suspended: bool,
}

async fn suspend_server(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<SuspendReq>) -> ApiResult<StatusCode> {
    let row: Option<(Uuid,)> = sqlx::query_as("UPDATE servers SET suspended = $3 WHERE id = $1 AND tenant_id = $2 RETURNING node_id")
        .bind(id)
        .bind(s.tenant_id)
        .bind(req.suspended)
        .fetch_optional(&s.db)
        .await?;
    let (node_id,) = row.ok_or(ApiError::NotFound)?;
    // Unterserver eines aufgeteilten Servers teilen das Paket – sie werden mitgesperrt/-freigegeben.
    let kids: Vec<(Uuid, Uuid)> = sqlx::query_as("UPDATE servers SET suspended = $2 WHERE parent_id = $1 RETURNING id, node_id").bind(id).bind(req.suspended).fetch_all(&s.db).await?;
    if req.suspended {
        // Gesperrte Server werden sofort beendet.
        let _ = s.node(node_id).await?.post(&format!("/api/servers/{id}/power"), &json!({"action": "kill"})).await;
        for (kid, knode) in &kids {
            if let Ok(n) = s.node(*knode).await {
                let _ = n.post(&format!("/api/servers/{kid}/power"), &json!({"action": "kill"})).await;
            }
        }
    }
    s.audit(Some(admin.id), Some(id), if req.suspended { "server.suspend" } else { "server.unsuspend" }, json!({})).await;
    let (external_id,): (Option<String>,) = sqlx::query_as("SELECT external_id FROM servers WHERE id = $1").bind(id).fetch_one(&s.db).await?;
    crate::webhooks::emit(&s, if req.suspended { "server.suspended" } else { "server.unsuspended" }, json!({ "server_id": id, "external_id": external_id })).await;
    Ok(StatusCode::NO_CONTENT)
}
