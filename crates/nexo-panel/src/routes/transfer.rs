//! Server zwischen Nodes verschieben (Admin): stoppen → Archiv → über das Panel zum neuen Node →
//! wiederherstellen (inkl. lokaler Backups) → umschalten → alten Node aufräumen → ggf. starten.
//! Schlägt etwas fehl, bleibt alles auf dem alten Node.
//!
//! Die Nodes bekommen keine Zugangsdaten zueinander – das Panel reicht die Daten durch.

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    routes::servers::{ServerRow, SERVER_COLS},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/servers/{id}/transfer", get(status).post(start))
        .route("/api/admin/transfer/suggestions", get(suggestions))
}

async fn status(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> Json<Value> {
    // Für die Anzeige wie bisher: state, step, error, from, to.
    Json(match crate::jobs::latest(&s, "transfer", Some(id)).await {
        Some(j) => json!({ "state": j["state"], "step": j["step"], "error": j["error"], "from": j["data"]["from"], "to": j["data"]["to"] }),
        None => Value::Null,
    })
}

#[derive(Deserialize)]
struct StartReq {
    /// Ziel-Node – oder statt dessen `cpu_class`: das Panel wählt den besten Node dieser Klasse.
    #[serde(default)]
    node_id: Option<Uuid>,
    /// `standard` | `performance` | `highend`: Umzug in diese CPU-Klasse (gebuchte Klasse wird umgestellt).
    #[serde(default)]
    cpu_class: Option<String>,
}

async fn node_name(s: &AppState, id: Uuid) -> ApiResult<String> {
    let r: Option<(String,)> = sqlx::query_as("SELECT name FROM nodes WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    Ok(r.ok_or_else(|| bad("Node existiert nicht"))?.0)
}

async fn start(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<StartReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row: ServerRow = sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers WHERE id = $1 AND tenant_id = $2"))
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let class = crate::routes::cpu::parse_class(r.cpu_class.as_deref())?;
    key_may_transfer(crate::routes::admin::is_api_key(&admin), r.node_id.is_some())?;
    let target = match (r.node_id, class) {
        (Some(n), _) => n,
        (None, Some(c)) => match pick_for_class(&s, &row, c, None).await? {
            Some(n) => n,
            None => {
                // Liegt schon auf einem Node dieser Klasse: nur die gebuchte Klasse umstellen.
                set_class(&s, id, c, admin.id).await?;
                let here = node_name(&s, row.node_id).await?;
                return Ok((StatusCode::OK, Json(json!({ "from": here, "to": here, "moved": false, "cpu_class": c }))));
            }
        },
        (None, None) => return Err(bad("node_id oder cpu_class angeben")),
    };
    let (from, to) = begin(&s, row, target, class, None, admin.id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "from": from, "to": to, "moved": true }))))
}

/// API-Schlüssel (Shop) dürfen nur in eine CPU-Klasse umziehen; einen bestimmten Ziel-Node wählen
/// nur angemeldete Admins – ein gestohlener Schlüssel soll Server nicht gezielt verschieben können.
fn key_may_transfer(api_key: bool, with_node: bool) -> ApiResult<()> {
    if api_key && with_node {
        return Err(ApiError::Denied("Mit API-Schlüsseln nur per cpu_class – einen bestimmten Ziel-Node wählt ein Admin in der Weboberfläche".into()));
    }
    Ok(())
}

/// Neue Paketwerte, die beim Umzug gleich mitgesetzt werden (RAM, CPU, Platte).
#[derive(Clone, Copy)]
pub struct NewLimits {
    pub memory_mb: i64,
    pub cpu_percent: i32,
    pub disk_mb: i64,
}

/// Gebuchte CPU-Klasse ohne Umzug umstellen (Server liegt schon auf einem Node dieser Klasse).
pub async fn set_class(s: &AppState, id: Uuid, class: &str, actor: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE servers SET cpu_class = $2 WHERE id = $1").bind(id).bind(class).execute(&s.db).await?;
    s.audit(Some(actor), Some(id), "server.cpu_class", json!({ "cpu_class": class, "moved": false })).await;
    Ok(())
}

/// Ziel-Node für einen Wechsel in die CPU-Klasse `class`. `None` = der aktuelle Node gehört schon
/// zu dieser Klasse (kein Umzug nötig). Geprüft wird mit den neuen Paketwerten, falls angegeben.
pub async fn pick_for_class(s: &AppState, row: &ServerRow, class: &'static str, limits: Option<NewLimits>) -> ApiResult<Option<Uuid>> {
    let mut cfg = crate::routes::cpu::settings(s).await?;
    if !cfg.enabled {
        return Err(bad("CPU-Klassen sind ausgeschaltet – bitte einen Ziel-Node angeben"));
    }
    if crate::routes::cpu::node_class(s, row.node_id, &cfg).await? == class {
        return Ok(None);
    }
    let (ports_needed,): (i64,) = sqlx::query_as("SELECT count(*) FROM allocations WHERE server_id = $1").bind(row.id).fetch_one(&s.db).await?;
    let ports_needed = ports_needed.max(1);
    let placement = crate::routes::capacity::settings(s).await?;
    let (mem, cpu) = limits.map_or((row.memory_mb, row.cpu_percent), |l| (l.memory_mb, l.cpu_percent));
    // Genau diese Klasse (kein Ausweichen) – der beste Node nach denselben Regeln wie beim Anlegen.
    cfg.upgrade = false;
    crate::routes::ports::ensure_for(s, ports_needed).await;
    Ok(Some(crate::routes::cpu::pick_node_except(s, mem, cpu as i64, ports_needed, Some(class), &cfg, &placement, Some(row.node_id)).await?))
}

/// Umzug starten (läuft im Hintergrund). Mit `class` wird die gebuchte Klasse, mit `limits` das
/// Paket beim Umschalten mit umgestellt – schlägt der Umzug fehl, bleibt beides beim Alten.
pub async fn begin(s: &AppState, row: ServerRow, target: Uuid, class: Option<&'static str>, limits: Option<NewLimits>, actor: Uuid) -> ApiResult<(String, String)> {
    let id = row.id;
    if row.node_id == target {
        return Err(bad("Der Server liegt schon auf diesem Node"));
    }
    let (ports_needed,): (i64,) = sqlx::query_as("SELECT count(*) FROM allocations WHERE server_id = $1").bind(id).fetch_one(&s.db).await?;
    let ports_needed = ports_needed.max(1);
    let placement = crate::routes::capacity::settings(s).await?;
    let (from, to) = (node_name(s, row.node_id).await?, node_name(s, target).await?);
    let (mem, cpu) = limits.map_or((row.memory_mb, row.cpu_percent), |l| (l.memory_mb, l.cpu_percent));
    // Vorab alles prüfen, was beim Anlegen auch geprüft wird (RAM, CPU, Ports, Last, Wartung).
    crate::routes::ports::ensure_for(s, ports_needed).await;
    let problems = crate::routes::cpu::node_problems(s, target, mem, cpu as i64, ports_needed, &placement).await?;
    if !problems.is_empty() {
        return Err(ApiError::Conflict(format!("{to} passt nicht: {}", problems.join(", "))));
    }
    s.node(target).await?.get::<Value>("/api/system").await.map_err(|_| ApiError::Conflict(format!("{to} ist nicht erreichbar")))?;
    if crate::jobs::running(s, "transfer", Some(id)).await {
        return Err(ApiError::Conflict("Dieser Server wird gerade umgezogen".into()));
    }
    let job = crate::jobs::create(s, "transfer", Some(id), "Vorbereiten", json!({ "from": from, "to": to, "source": row.node_id, "target": target, "cpu_class": class })).await?;
    let s2 = s.clone();
    tokio::spawn(async move {
        let res = run(&s2, &row, target, job, class, limits).await;
        let error = res.as_ref().err().map(|e| e.to_string());
        crate::jobs::finish(&s2, job, match &error {
            None => Ok("Fertig"),
            Some(e) => Err(e.clone()),
        })
        .await;
        if error.is_none() {
            let address = address_of(&s2, row.id).await.unwrap_or_default();
            crate::webhooks::emit_server(&s2, "server.transferred", row.id, json!({ "from_node": row.node_id, "to_node": target, "address": address, "cpu_class": class })).await;
            // Kunden informieren: die Adresse hat sich geändert.
            crate::notify::server_event(&s2, row.id, crate::notify::Event::Moved, &[("address", address.as_str())]).await;
        }
        if let Some(e) = &error {
            crate::jobs::step(&s2, job, "Abgebrochen – Server bleibt auf dem alten Node").await;
            crate::notify::admin_event(&s2, crate::notify::Event::TransferFailed, Some(row.id), &[("server", row.name.as_str()), ("error", e.as_str())]).await;
        }
        s2.audit(Some(actor), Some(row.id), "server.transfer", json!({ "from": row.node_id, "to": target, "ok": res.is_ok(), "error": error, "cpu_class": class })).await;
    });
    Ok((from, to))
}

/// Öffentliche Adresse eines Servers (IP des Nodes, wenn auf 0.0.0.0 vergeben).
async fn address_of(s: &AppState, server: Uuid) -> Option<String> {
    let r: Option<(String, i32, String)> = sqlx::query_as(
        "SELECT a.ip, a.port, n.public_ip FROM allocations a JOIN nodes n ON n.id = a.node_id WHERE a.server_id = $1 ORDER BY a.is_primary DESC, a.port LIMIT 1",
    )
    .bind(server)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    r.map(|(ip, port, public)| format!("{}:{port}", if ip == "0.0.0.0" || ip.is_empty() { public } else { ip }))
}

async fn wait_state(node: &crate::node_client::NodeClient, id: Uuid, want: &str, secs: u64) -> anyhow::Result<()> {
    for _ in 0..secs {
        let v: Value = node.get(&format!("/api/servers/{id}")).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        if v["state"] == want {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    anyhow::bail!("Zeitüberschreitung (Zustand {want})")
}

async fn wait_backup(node: &crate::node_client::NodeClient, id: Uuid, bid: Uuid) -> anyhow::Result<()> {
    for _ in 0..(3 * 3600) {
        let list: Vec<Value> = node.get(&format!("/api/servers/{id}/backups")).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(b) = list.iter().find(|b| b["id"] == bid.to_string()) {
            match b["state"].as_str() {
                Some("ok") => return Ok(()),
                Some("failed") => anyhow::bail!("Archiv fehlgeschlagen: {}", b["error"].as_str().unwrap_or("?")),
                _ => {}
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    anyhow::bail!("Archiv dauerte zu lange")
}

/// Archiv vom alten zum neuen Node durchreichen (Datenstrom, nichts landet auf dem Panel).
async fn copy_archive(src: &crate::node_client::NodeClient, dst: &crate::node_client::NodeClient, id: Uuid, bid: Uuid) -> anyhow::Result<()> {
    let resp = src.get_stream(&format!("/api/servers/{id}/backups/{bid}/download")).await.map_err(|e| anyhow::anyhow!("Herunterladen: {e}"))?;
    dst.put_stream(&format!("/api/servers/{id}/backups/{bid}/receive"), reqwest::Body::wrap_stream(resp.bytes_stream())).await.map_err(|e| anyhow::anyhow!("Übertragen: {e}"))?;
    Ok(())
}

async fn run(s: &AppState, row: &ServerRow, target: Uuid, job: Uuid, class: Option<&'static str>, limits: Option<NewLimits>) -> anyhow::Result<()> {
    let id = row.id;
    let src = s.node(row.node_id).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    let dst = s.node(target).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    // Ports auf dem Ziel reservieren (gleich viele wie bisher).
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM allocations WHERE server_id = $1 AND node_id = $2").bind(id).bind(row.node_id).fetch_one(&s.db).await?;
    let blocked = crate::routes::ports::blocked_ports(s, target).await;
    let mut tx = s.db.begin().await?;
    let ports = crate::routes::ports::pick_free(&mut tx, id, target, count.max(1), None, &blocked).await?;
    anyhow::ensure!(ports.len() as i64 >= count.max(1), "Nicht genug freie Ports auf dem Ziel-Node");
    for (aid, ..) in &ports {
        sqlx::query("UPDATE allocations SET server_id = $1, is_primary = false WHERE id = $2").bind(id).bind(aid).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    let new_ids: Vec<Uuid> = ports.iter().map(|p| p.0).collect();
    crate::jobs::merge(s, job, json!({ "new_allocs": new_ids })).await;
    let release = |s: &AppState| {
        let (db, ids) = (s.db.clone(), new_ids.clone());
        async move {
            let _ = sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false WHERE id = ANY($1)").bind(&ids).execute(&db).await;
        }
    };

    let live: Value = src.get(&format!("/api/servers/{id}")).await.map_err(|e| anyhow::anyhow!("Alter Node: {e}"))?;
    let was_running = live["state"] != "offline";
    let bid = Uuid::now_v7();
    crate::jobs::merge(s, job, json!({ "was_running": was_running, "bid": bid })).await;
    let mut created = false;
    let result: anyhow::Result<()> = async {
        if was_running {
            crate::jobs::step(s, job, "Server wird gestoppt").await;
            let _ = src.post(&format!("/api/servers/{id}/power"), &json!({ "action": "stop" })).await;
            if wait_state(&src, id, "offline", 180).await.is_err() {
                let _ = src.post(&format!("/api/servers/{id}/power"), &json!({ "action": "kill" })).await;
                wait_state(&src, id, "offline", 30).await?;
            }
        }
        crate::jobs::step(s, job, "Dateien werden verpackt").await;
        src.post(&format!("/api/servers/{id}/backups"), &json!({ "id": bid, "ignore": [] })).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        wait_backup(&src, id, bid).await?;

        crate::jobs::step(s, job, "Server wird auf dem neuen Node angelegt").await;
        let tpl: (Value,) = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(row.template_id).fetch_one(&s.db).await?;
        let template: Option<nexo_common::template::Template> = serde_json::from_value(tpl.0.clone()).ok();
        let (_, ip, port) = &ports[0];
        let set = crate::routes::sleep::settings(s).await;
        let (sleep_enabled, auto_update): (Option<bool>, Option<bool>) = sqlx::query_as("SELECT sleep_enabled, auto_update FROM servers_all WHERE id = $1").bind(id).fetch_one(&s.db).await?;
        dst.post(
            "/api/servers",
            &json!({
                "id": id, "name": row.name, "template": tpl.0, "image": row.image, "env": row.env,
                "limits": match limits {
                    Some(l) => json!({ "memory_mb": l.memory_mb, "cpu_percent": l.cpu_percent, "disk_mb": l.disk_mb }),
                    None => live["limits"].clone(),
                },
                "allocation": { "ip": ip, "port": port, "additional_ports": ports[1..].iter().map(|p| p.2).collect::<Vec<_>>() },
                "install": false, "installed": true, "auto_update": auto_update,
                "sleep": crate::routes::sleep::node_spec(set, template.as_ref(), sleep_enabled, *port),
            }),
        )
        .await
        .map_err(|e| anyhow::anyhow!("Anlegen: {e}"))?;
        created = true;
        crate::jobs::merge(s, job, json!({ "created": true })).await;

        crate::jobs::step(s, job, "Dateien werden übertragen").await;
        copy_archive(&src, &dst, id, bid).await?;
        crate::jobs::step(s, job, "Dateien werden entpackt").await;
        dst.post(&format!("/api/servers/{id}/backups/{bid}/restore"), &json!({ "paths": [] })).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        tokio::time::sleep(Duration::from_secs(2)).await;
        wait_state(&dst, id, "offline", 3 * 3600).await?;
        let logs: Vec<String> = dst.get(&format!("/api/servers/{id}/logs")).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        anyhow::ensure!(logs.iter().rev().take(5).any(|l| l.contains("Backup wiederhergestellt")), "Entpacken auf dem neuen Node fehlgeschlagen");

        // Lokale Backups ziehen mit um (extern gesicherte bleiben, wo sie sind).
        let local: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM backups WHERE server_id = $1 AND state = 'ok' AND local").bind(id).fetch_all(&s.db).await?;
        for (i, (b,)) in local.iter().enumerate() {
            crate::jobs::step(s, job, &format!("Backups werden übertragen ({}/{})", i + 1, local.len())).await;
            copy_archive(&src, &dst, id, *b).await?;
        }
        Ok(())
    }
    .await;

    if let Err(e) = result {
        // Zurück auf Anfang: Ziel aufräumen, Ports freigeben, alter Node läuft weiter.
        if created {
            let _ = dst.delete(&format!("/api/servers/{id}")).await;
        }
        release(s).await;
        let _ = src.delete(&format!("/api/servers/{id}/backups/{bid}")).await;
        if was_running {
            let _ = src.post(&format!("/api/servers/{id}/power"), &json!({ "action": "start" })).await;
        }
        return Err(e);
    }

    crate::jobs::step(s, job, "Umschalten").await;
    let mut tx = s.db.begin().await?;
    // Rollen der Ports (Spiel-Zusatzport/gebucht) in gleicher Reihenfolge auf die neuen Ports übertragen.
    let roles: Vec<Option<String>> = sqlx::query_scalar("SELECT var FROM allocations WHERE server_id = $1 AND node_id = $2 ORDER BY is_primary DESC, port").bind(id).bind(row.node_id).fetch_all(&mut *tx).await?;
    for (p, var) in ports.iter().zip(roles.iter()).skip(1) {
        sqlx::query("UPDATE allocations SET var = $2 WHERE id = $1").bind(p.0).bind(var).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false WHERE server_id = $1 AND node_id = $2").bind(id).bind(row.node_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE allocations SET is_primary = (id = $2) WHERE server_id = $1").bind(id).bind(ports[0].0).execute(&mut *tx).await?;
    sqlx::query("UPDATE servers SET node_id = $2 WHERE id = $1").bind(id).bind(target).execute(&mut *tx).await?;
    // Gebuchte Klasse und neues Paket gelten ab hier – zusammen mit dem Umschalten.
    if let Some(c) = class {
        sqlx::query("UPDATE servers SET cpu_class = $2 WHERE id = $1").bind(id).bind(c).execute(&mut *tx).await?;
    }
    if let Some(l) = limits {
        sqlx::query("UPDATE servers SET memory_mb = $2, cpu_percent = $3, disk_mb = $4 WHERE id = $1").bind(id).bind(l.memory_mb).bind(l.cpu_percent).bind(l.disk_mb).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    crate::jobs::merge(s, job, json!({ "switched": true })).await;
    let _ = dst.delete(&format!("/api/servers/{id}/backups/{bid}")).await;
    crate::jobs::step(s, job, "Alter Node wird aufgeräumt").await;
    // Mit langem Zeitlimit (große Spielstände). Klappt es trotzdem nicht (Node kurz weg), räumt die
    // stündliche Prüfung den Rest später ab (siehe trash::moved_leftovers).
    if let Err(e) = src.delete_long(&format!("/api/servers/{id}")).await {
        if !matches!(e, crate::error::ApiError::NotFound) {
            tracing::warn!(server = %id, "Alter Node nicht aufgeräumt, wird später erneut versucht: {e}");
        }
    }
    if was_running {
        crate::jobs::step(s, job, "Server wird gestartet").await;
        if let Err(e) = crate::routes::ports::assign_port_vars(s, id).await {
            tracing::warn!(server = %id, "Zusatzports nach Umzug: {e}");
        }
        let _ = dst.post(&format!("/api/servers/{id}/power"), &json!({ "action": "start" })).await;
    }
    s.server_states.lock().unwrap().remove(&id);
    Ok(())
}

/// Vorschläge: Nodes über 90 % belegt → passenden Server auf den Node mit dem meisten Platz.
async fn suggestions(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    type N = (Uuid, String, i64, i64);
    let nodes: Vec<N> = sqlx::query_as(
        "SELECT n.id, n.name, n.memory_mb * n.overbook_percent / 100, COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT
         FROM nodes n WHERE n.tenant_id = $1 AND NOT n.maintenance ORDER BY n.name",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let mut out = Vec::new();
    for (nid, name, cap, used) in &nodes {
        if *cap <= 0 || (*used as f64) < *cap as f64 * 0.9 {
            continue;
        }
        let Some((tid, tname, tcap, tused)) = nodes.iter().filter(|n| n.0 != *nid).max_by_key(|n| n.2 - n.3) else { continue };
        let room = tcap - tused;
        let srv: Option<(Uuid, String, i64)> = sqlx::query_as("SELECT id, name, memory_mb FROM servers WHERE node_id = $1 AND memory_mb <= $2 ORDER BY memory_mb DESC LIMIT 1")
            .bind(nid)
            .bind(room.min(used - cap * 8 / 10).max(room / 2))
            .fetch_optional(&s.db)
            .await?;
        if let Some((sid, sname, mem)) = srv.filter(|x| x.2 <= room) {
            out.push(json!({
                "server_id": sid, "server": sname, "memory_mb": mem, "from_id": nid, "from": name, "to_id": tid, "to": tname,
                "reason": format!("{name} ist zu {} % belegt, {tname} hat {} MB frei", used * 100 / cap, room),
            }));
        }
    }
    Ok(Json(json!(out)))
}

/// Nach einem Panel-Neustart: halbfertigen Umzug zurücksetzen – oder, falls schon umgeschaltet, abschließen.
pub async fn recover(s: &AppState, _job: Uuid, server: Option<Uuid>, data: &Value) -> Result<String, String> {
    let Some(id) = server else { return Err("Server gelöscht".into()) };
    let uuid = |k: &str| data.get(k).and_then(Value::as_str).and_then(|v| v.parse::<Uuid>().ok());
    let (Some(source), Some(target)) = (uuid("source"), uuid("target")) else { return Err("abgebrochen".into()) };
    let was_running = data["was_running"].as_bool().unwrap_or(false);
    let bid = uuid("bid");
    let (src, dst) = (s.node(source).await.ok(), s.node(target).await.ok());
    if data["switched"].as_bool() == Some(true) {
        if let Some(src) = &src {
            let _ = src.delete_long(&format!("/api/servers/{id}")).await;
        }
        if let Some(dst) = &dst {
            if let Some(b) = bid {
                let _ = dst.delete(&format!("/api/servers/{id}/backups/{b}")).await;
            }
            if was_running {
                let _ = crate::routes::ports::assign_port_vars(s, id).await;
                let _ = dst.post(&format!("/api/servers/{id}/power"), &json!({ "action": "start" })).await;
            }
        }
        return Ok("Fertig (nach Neustart des Panels abgeschlossen)".into());
    }
    if data["created"].as_bool() == Some(true) {
        if let Some(dst) = &dst {
            let _ = dst.delete(&format!("/api/servers/{id}")).await;
        }
    }
    let allocs: Vec<Uuid> = data["new_allocs"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()?.parse().ok()).collect()).unwrap_or_default();
    let _ = sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false WHERE id = ANY($1) AND node_id = $2").bind(&allocs).bind(target).execute(&s.db).await;
    if let Some(src) = &src {
        if let Some(b) = bid {
            let _ = src.delete(&format!("/api/servers/{id}/backups/{b}")).await;
        }
        if was_running {
            let _ = src.post(&format!("/api/servers/{id}/power"), &json!({ "action": "start" })).await;
        }
    }
    Err("Panel wurde neu gestartet – Umzug zurückgesetzt, der Server bleibt auf dem alten Node".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_transfer_only_by_class() {
        assert!(key_may_transfer(true, false).is_ok(), "Schlüssel mit cpu_class");
        assert!(key_may_transfer(true, true).is_err(), "Schlüssel mit node_id");
        assert!(key_may_transfer(false, true).is_ok(), "Admin in der Weboberfläche mit node_id");
        assert!(key_may_transfer(false, false).is_ok());
    }
}
