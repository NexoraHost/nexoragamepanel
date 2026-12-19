//! Ports automatisch vergeben: Jeder Node bekommt aus einem einstellbaren Bereich einen Block
//! Ports; wird der Vorrat knapp, kommt der nächste Block dazu. Ports, auf denen Programme des
//! Nodes selbst lauschen (z. B. SSH, Webserver), werden übersprungen. Von Hand eingetragene
//! Ports bleiben unangetastet. Abschaltbar – dann pflegt der Admin die Ports selbst.

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{extract::State, routing::get, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, time::Duration};
use uuid::Uuid;

/// Unter so vielen freien Ports wird nachgefüllt.
pub const MIN_FREE: i64 = 10;

/// Ports, die nie an Gameserver gehen (SSH, SFTP, MariaDB, Node-API, Web), auch wenn der Node
/// gerade nicht erreichbar ist und seine belegten Ports nicht melden kann.
pub const ALWAYS_RESERVED: [i32; 6] = [22, 80, 443, 2022, 3306, 8443];

/// SQL: Zuweisung `a` überschneidet sich mit `b` (gleicher Node und Port, gleiche IP oder eine
/// von beiden gilt für alle Adressen). So prüfen Panel, Datenbank-Sperre und Warnungen gleich.
pub const OVERLAP_SQL: &str = "b.node_id = a.node_id AND b.port = a.port AND b.id <> a.id
    AND (b.ip = a.ip OR b.ip IN ('0.0.0.0', '', '::') OR a.ip IN ('0.0.0.0', '', '::'))";

/// Ports, die auf dem Node gerade nicht vergeben werden dürfen: was der Node selbst braucht und
/// worauf Programme des Hosts lauschen (z. B. SSH, Webserver, Datenbank). Antwortet der Node
/// nicht schnell, gilt nur die feste Liste.
pub async fn blocked_ports(s: &AppState, node: Uuid) -> Vec<i32> {
    let mut out: Vec<i32> = ALWAYS_RESERVED.to_vec();
    if let Ok(n) = s.node(node).await {
        if let Ok(Ok(sys)) = tokio::time::timeout(Duration::from_secs(3), n.get::<Value>("/api/system")).await {
            for key in ["listen_ports", "reserved_ports"] {
                out.extend(sys.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_i64).map(|p| p as i32));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Ports, die einem Server auf dem Node gerade nicht gehören dürften: die eigenen des Nodes und
/// (im Bridge-Modus) alles, worauf Programme des Hosts lauschen – außer den Ports schlafender
/// Server, auf denen der Node zum Aufwecken selbst lauscht. Node nicht erreichbar → feste Liste.
pub async fn foreign_ports(s: &AppState, node: Uuid) -> Vec<i32> {
    let mut out: Vec<i32> = ALWAYS_RESERVED.to_vec();
    let Ok(n) = s.node(node).await else { return out };
    let t = Duration::from_secs(3);
    let (sys, list) = tokio::join!(tokio::time::timeout(t, n.get::<Value>("/api/system")), tokio::time::timeout(t, n.get::<Vec<Value>>("/api/servers")));
    let Ok(Ok(sys)) = sys else { return out };
    let nums = |k: &str| sys.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_i64).map(|p| p as i32).collect::<Vec<i32>>();
    out.extend(nums("reserved_ports"));
    if sys.get("network_mode").and_then(Value::as_str) != Some("host") {
        let sleeping: Vec<Uuid> = match list {
            Ok(Ok(l)) => l.iter().filter(|v| v.get("sleeping").and_then(Value::as_bool) == Some(true)).filter_map(|v| v.get("id")?.as_str()?.parse().ok()).collect(),
            // Ohne Liste lieber nichts als „belegt“ melden, was ein schlafender Server sein könnte.
            _ => return out,
        };
        let asleep: Vec<i32> = sqlx::query_scalar("SELECT port FROM allocations WHERE server_id = ANY($1)").bind(&sleeping).fetch_all(&s.db).await.unwrap_or_default();
        out.extend(nums("listen_ports").into_iter().filter(|p| !asleep.contains(p)));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Freie Ports des Nodes für `server` sperren (noch nicht zuweisen): keine Ports aus `blocked`,
/// keine, die (auf derselben oder „allen“ Adressen) schon einem anderen Server gehören, und
/// jede Portnummer nur einmal. `ip`: nur Ports dieser Adresse (Zusatzports zum Hauptport).
pub async fn pick_free(
    tx: &mut sqlx::PgConnection,
    server: Uuid,
    node: Uuid,
    count: i64,
    ip: Option<&str>,
    blocked: &[i32],
) -> sqlx::Result<Vec<(Uuid, String, i32)>> {
    let rows: Vec<(Uuid, String, i32)> = sqlx::query_as(&format!(
        "SELECT a.id, a.ip, a.port FROM allocations a
         WHERE a.node_id = $1 AND a.server_id IS NULL AND ($3::text IS NULL OR a.ip = $3) AND NOT (a.port = ANY($4))
           AND NOT EXISTS (SELECT 1 FROM allocations b WHERE {OVERLAP_SQL} AND b.server_id IS NOT NULL AND b.server_id <> $5)
         ORDER BY a.ip, a.port LIMIT $2 FOR UPDATE OF a SKIP LOCKED"
    ))
    .bind(node)
    .bind(count + 20)
    .bind(ip)
    .bind(blocked)
    .bind(server)
    .fetch_all(tx)
    .await?;
    let mut seen = HashSet::new();
    Ok(rows.into_iter().filter(|r| seen.insert(r.2)).take(count.max(0) as usize).collect())
}

pub fn router() -> Router<AppState> {
    // Unter /api/admin/settings → für API-Schlüssel gesperrt.
    Router::new()
        .route("/api/admin/settings/ports", get(get_settings).put(put_settings))
        .route("/api/admin/allocations/{id}/reassign", axum::routing::post(reassign))
}

/// Einem Server statt dieses Ports (doppelt vergeben oder vom Node belegt) einen sicheren freien
/// geben – mit derselben Rolle (Hauptport, Spiel-Zusatzport oder gebuchter Port). Der Node
/// übernimmt ihn beim nächsten Neustart des Servers.
async fn reassign(AdminUser(admin): AdminUser, State(s): State<AppState>, axum::extract::Path(aid): axum::extract::Path<Uuid>) -> ApiResult<Json<Value>> {
    use crate::error::ApiError;
    let row: Option<(Uuid, Uuid, String, i32, bool, Option<String>)> = sqlx::query_as(
        "SELECT a.server_id, a.node_id, a.ip, a.port, a.is_primary, a.var FROM allocations a JOIN nodes n ON n.id = a.node_id
         WHERE a.id = $1 AND n.tenant_id = $2 AND a.server_id IS NOT NULL",
    )
    .bind(aid)
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    let (server, node_id, ip, old, primary, var) = row.ok_or(ApiError::NotFound)?;
    ensure_for(&s, 1).await;
    let blocked = blocked_ports(&s, node_id).await;
    let mut tx = s.db.begin().await?;
    let mine = server_allocs(&mut tx, server).await?;
    let skip: Vec<i32> = blocked.iter().copied().chain(mine.iter().map(|a| a.2)).collect();
    let mut pick = pick_free(&mut tx, server, node_id, 1, Some(&ip), &skip).await?;
    // Einziger Port des Servers: darf auch von einer anderen Adresse des Nodes kommen.
    if pick.is_empty() && primary && mine.len() == 1 {
        pick = pick_free(&mut tx, server, node_id, 1, None, &skip).await?;
    }
    let Some((new_id, _, port)) = pick.into_iter().next() else {
        return Err(ApiError::Conflict("Auf dem Node ist kein passender Port mehr frei – bitte zuerst Ports hinzufügen".into()));
    };
    sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false, var = NULL WHERE id = $1").bind(aid).execute(&mut *tx).await?;
    sqlx::query("UPDATE allocations SET server_id = $1, is_primary = $2, var = $3 WHERE id = $4").bind(server).bind(primary).bind(&var).bind(new_id).execute(&mut *tx).await?;
    let (env, tdata, sleep_enabled): (Value, Option<Value>, Option<bool>) =
        sqlx::query_as("SELECT v.env, t.data, v.sleep_enabled FROM servers v LEFT JOIN templates t ON t.id = v.template_id WHERE v.id = $1")
            .bind(server)
            .fetch_one(&mut *tx)
            .await?;
    let mut env: std::collections::BTreeMap<String, String> = serde_json::from_value(env).unwrap_or_default();
    if let Some(v) = &var {
        env.insert(v.clone(), port.to_string());
        sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(server).bind(json!(env)).execute(&mut *tx).await?;
    }
    push_allocation(&s, &mut tx, server, node_id, var.as_ref().map(|_| &env)).await?;
    tx.commit().await?;
    // Schlafmodus fragt den Hauptport (bzw. Hauptport + Abstand) ab.
    if primary {
        let template = tdata.and_then(|d| serde_json::from_value::<nexo_common::template::Template>(d).ok());
        let spec = crate::routes::sleep::node_spec(crate::routes::sleep::settings(&s).await, template.as_ref(), sleep_enabled, port);
        if let Ok(n) = s.node(node_id).await {
            let _ = n.patch(&format!("/api/servers/{server}"), &json!({ "sleep": spec })).await;
        }
    }
    s.audit(Some(admin.id), Some(server), "server.port_reassign", json!({ "old": old, "new": port })).await;
    Ok(Json(json!({ "port": port, "old": old })))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PortSettings {
    pub auto: bool,
    pub from: i32,
    pub to: i32,
    pub block: i32,
}

impl Default for PortSettings {
    fn default() -> Self {
        Self { auto: true, from: 25565, to: 26565, block: 100 }
    }
}

pub async fn settings(s: &AppState) -> PortSettings {
    sqlx::query_as::<_, (bool, i32, i32, i32)>("SELECT ports_auto, ports_from, ports_to, ports_block FROM panel_settings WHERE tenant_id = $1")
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .map(|(auto, from, to, block)| PortSettings { auto, from, to, block })
        .unwrap_or_default()
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> Json<PortSettings> {
    Json(settings(&s).await)
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(p): Json<PortSettings>) -> ApiResult<Json<Value>> {
    if !(1024..=65535).contains(&p.from) || !(1024..=65535).contains(&p.to) || p.to < p.from {
        return Err(bad("Bereich: 1024–65535, „bis“ nicht kleiner als „von“"));
    }
    if !(10..=1000).contains(&p.block) {
        return Err(bad("Blockgröße: 10–1000 Ports"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, ports_auto, ports_from, ports_to, ports_block) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (tenant_id) DO UPDATE SET ports_auto = $2, ports_from = $3, ports_to = $4, ports_block = $5",
    )
    .bind(s.tenant_id)
    .bind(p.auto)
    .bind(p.from)
    .bind(p.to)
    .bind(p.block)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "settings.ports", json!(p)).await;
    let added = ensure(&s).await;
    Ok(Json(json!({ "added": added })))
}

/// Nodes mit zu wenig freien Ports nachfüllen (bei ausgeschalteter Automatik: nichts). Liefert die Anzahl neuer Ports.
pub async fn ensure(s: &AppState) -> u64 {
    ensure_for(s, MIN_FREE).await
}

/// Wie `ensure`, aber mindestens `need` freie Ports je Node (z. B. Server mit Zusatz-Ports).
pub async fn ensure_for(s: &AppState, need: i64) -> u64 {
    let cfg = settings(s).await;
    if !cfg.auto {
        return 0;
    }
    let nodes: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT n.id, n.public_ip, (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL)
         FROM nodes n WHERE n.tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let mut added = 0;
    for (id, ip, free) in nodes {
        if free >= need.max(MIN_FREE) {
            continue;
        }
        match fill(s, id, &ip, &cfg).await {
            Ok(n) => added += n,
            Err(e) => tracing::warn!(node = %id, "Ports automatisch vergeben: {e}"),
        }
    }
    added
}

async fn fill(s: &AppState, node: Uuid, ip: &str, cfg: &PortSettings) -> anyhow::Result<u64> {
    let existing: HashSet<i32> = sqlx::query_scalar("SELECT port FROM allocations WHERE node_id = $1").bind(node).fetch_all(&s.db).await?.into_iter().collect();
    // Vom Host belegte und vom Node selbst gebrauchte Ports überspringen.
    let busy: HashSet<i32> = blocked_ports(s, node).await.into_iter().collect();
    let ports: Vec<i32> = (cfg.from..=cfg.to).filter(|p| !existing.contains(p) && !busy.contains(p)).take(cfg.block as usize).collect();
    if ports.is_empty() {
        return Ok(0);
    }
    let added = sqlx::query("INSERT INTO allocations (id, node_id, ip, port) SELECT gen_random_uuid(), $1, $2, p FROM unnest($3::int[]) AS p ON CONFLICT DO NOTHING")
        .bind(node)
        .bind(ip)
        .bind(&ports)
        .execute(&s.db)
        .await?
        .rows_affected();
    if added > 0 {
        tracing::info!(%node, added, "Ports automatisch vergeben ({}–{})", ports[0], ports[ports.len() - 1]);
    }
    Ok(added)
}

/// Alle 2 Minuten prüfen (neue Nodes, knapper Vorrat).
pub async fn worker(s: AppState) {
    loop {
        ensure(&s).await;
        tokio::time::sleep(Duration::from_secs(120)).await;
    }
}

/// Woher der Port einer Port-Variable kommt.
#[derive(Debug, PartialEq, Eq)]
pub enum PortSource {
    /// Schon zugeordneter Port dieser Variable.
    Mine(i32),
    /// Freier Zusatzport des Servers, auf den die Variable schon zeigt (ältere Server, von Hand eingerichtet).
    Claim(i32),
    /// Neuer Port aus dem Vorrat des Nodes.
    New,
}

/// `active`: Port-Variablen mit Wert (leer = aus, z. B. RCON) samt aktuellem Wert, `mine`: Ports,
/// die schon einer Variable gehören, `booked`: gebuchte Zusatzports ohne Zuordnung. Gebuchte Ports
/// werden nur übernommen, wenn die Variable bereits auf genau diesen Port zeigt.
pub fn plan_port_vars(active: &[(String, String)], mine: &[(String, i32)], booked: &[i32]) -> Vec<(String, PortSource)> {
    let mut claimed: HashSet<i32> = HashSet::new();
    active
        .iter()
        .map(|(env, value)| {
            if let Some((_, p)) = mine.iter().find(|(e, _)| e == env) {
                return (env.clone(), PortSource::Mine(*p));
            }
            match value.trim().parse::<i32>() {
                Ok(p) if booked.contains(&p) && claimed.insert(p) => (env.clone(), PortSource::Claim(p)),
                _ => (env.clone(), PortSource::New),
            }
        })
        .collect()
}

type AllocRow = (Uuid, String, i32, bool, Option<String>);

async fn server_allocs(tx: &mut sqlx::PgConnection, id: Uuid) -> sqlx::Result<Vec<AllocRow>> {
    sqlx::query_as("SELECT id, ip, port, is_primary, var FROM allocations WHERE server_id = $1 ORDER BY is_primary DESC, port FOR UPDATE")
        .bind(id)
        .fetch_all(tx)
        .await
}

/// Einen freien Port des Nodes (gleiche IP wie der Hauptport) dem Server geben.
async fn take_free(tx: &mut sqlx::PgConnection, id: Uuid, node_id: Uuid, ip: &str, var: Option<&str>, blocked: &[i32]) -> sqlx::Result<Option<i32>> {
    // Ports, die der Server schon hat, nicht ein zweites Mal (andere IP, gleiche Nummer).
    let mine: Vec<i32> = sqlx::query_scalar("SELECT port FROM allocations WHERE server_id = $1").bind(id).fetch_all(&mut *tx).await?;
    let skip: Vec<i32> = blocked.iter().chain(mine.iter()).copied().collect();
    let Some((aid, _, port)) = pick_free(&mut *tx, id, node_id, 1, Some(ip), &skip).await?.into_iter().next() else { return Ok(None) };
    sqlx::query("UPDATE allocations SET server_id = $1, is_primary = false, var = $3 WHERE id = $2").bind(id).bind(aid).bind(var).execute(&mut *tx).await?;
    Ok(Some(port))
}

/// Sorgt dafür, dass jede Port-Variable (Query, RCON, Reliable …) einen eigenen, weitergeleiteten
/// Port des Servers hat: fehlende kommen aus dem Vorrat des Nodes, nicht mehr gebrauchte (Variable
/// leer oder Gem gewechselt) werden frei. Gebuchte Zusatzports des Kunden bleiben unangetastet.
/// Meldet Ports und Variablen dem Node (gelten ab dem nächsten Start).
pub async fn assign_port_vars(s: &AppState, id: Uuid) -> crate::error::ApiResult<()> {
    use crate::error::ApiError;
    use std::collections::BTreeMap;
    let row: Option<(Uuid, Value, Option<Value>)> = sqlx::query_as(
        "SELECT v.node_id, v.env, t.data FROM servers v LEFT JOIN templates t ON t.id = v.template_id WHERE v.id = $1 AND v.tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    let Some((node_id, env, data)) = row else { return Ok(()) };
    let template = data.and_then(|d| serde_json::from_value::<nexo_common::template::Template>(d).ok());
    let mut env: BTreeMap<String, String> = serde_json::from_value(env).unwrap_or_default();
    let active: Vec<(String, String)> = template
        .as_ref()
        .map(|t| t.port_vars().iter().map(|v| (v.env.clone(), env.get(&v.env).cloned().unwrap_or_else(|| v.default.clone()))).filter(|(_, val)| !val.trim().is_empty()).collect())
        .unwrap_or_default();
    if !active.is_empty() {
        ensure_for(s, active.len() as i64).await;
    }
    let blocked = blocked_ports(s, node_id).await;
    let mut tx = s.db.begin().await?;
    let allocs = server_allocs(&mut tx, id).await?;
    let Some((_, ip, main, _, _)) = allocs.first().cloned() else { return Ok(()) };
    let mut changed = false;
    // Zuordnungen, die nicht mehr gebraucht werden, freigeben.
    for (aid, _, _, primary, var) in &allocs {
        if let (false, Some(v)) = (primary, var) {
            if !active.iter().any(|(e, _)| e == v) {
                sqlx::query("UPDATE allocations SET server_id = NULL WHERE id = $1").bind(aid).execute(&mut *tx).await?;
                changed = true;
            }
        }
    }
    let mine: Vec<(String, i32)> = allocs.iter().filter(|a| !a.3 && a.1 == ip).filter_map(|a| a.4.clone().map(|v| (v, a.2))).collect();
    let booked: Vec<i32> = allocs.iter().filter(|a| !a.3 && a.1 == ip && a.4.is_none() && a.2 != main).map(|a| a.2).collect();
    for (env_name, source) in plan_port_vars(&active, &mine, &booked) {
        let port = match source {
            PortSource::Mine(p) => p,
            PortSource::Claim(p) => {
                sqlx::query("UPDATE allocations SET var = $3 WHERE server_id = $1 AND port = $2 AND ip = $4").bind(id).bind(p).bind(&env_name).bind(&ip).execute(&mut *tx).await?;
                changed = true;
                p
            }
            PortSource::New => {
                changed = true;
                take_free(&mut tx, id, node_id, &ip, Some(&env_name), &blocked)
                    .await?
                    .ok_or_else(|| ApiError::Conflict(format!("Für „{env_name}“ ist auf dem Node kein Port mehr frei – bitte Ports ergänzen")))?
            }
        };
        if env.get(&env_name).map(|v| v.trim()) != Some(port.to_string().as_str()) {
            env.insert(env_name, port.to_string());
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(id).bind(json!(env)).execute(&mut *tx).await?;
    push_allocation(s, &mut tx, id, node_id, Some(&env)).await?;
    tx.commit().await?;
    tracing::info!(server = %id, "Spiel-Zusatzports zugeteilt");
    Ok(())
}

/// Aktuelle Ports (und optional Variablen) an den Node melden – innerhalb der Transaktion, damit
/// bei einem Fehler des Nodes nichts gespeichert wird.
async fn push_allocation(s: &AppState, tx: &mut sqlx::PgConnection, id: Uuid, node_id: Uuid, env: Option<&std::collections::BTreeMap<String, String>>) -> crate::error::ApiResult<()> {
    let allocs: Vec<(String, i32, bool)> = sqlx::query_as("SELECT ip, port, is_primary FROM allocations WHERE server_id = $1 AND node_id = $2 ORDER BY is_primary DESC, port")
        .bind(id)
        .bind(node_id)
        .fetch_all(&mut *tx)
        .await?;
    let Some((ip, main, _)) = allocs.first().cloned() else { return Ok(()) };
    let extra: Vec<i32> = allocs.iter().skip(1).filter(|a| a.0 == ip).map(|a| a.1).collect();
    let mut body = json!({ "allocation": { "ip": ip, "port": main, "additional_ports": extra } });
    if let Some(env) = env {
        body["env"] = json!(env);
    }
    // Kurzes Zeitlimit: Die Transaktion hält solange Zeilensperren und eine Datenbank-Verbindung.
    if s.node_down(node_id) {
        return Err(crate::error::ApiError::Node("Node nicht erreichbar".into()));
    }
    let node = s.node(node_id).await?;
    match tokio::time::timeout(std::time::Duration::from_secs(15), node.patch(&format!("/api/servers/{id}"), &body)).await {
        Ok(r) => r,
        Err(_) => Err(crate::error::ApiError::Node("Node antwortet nicht".into())),
    }
}

/// Gebuchte Zusatzports (vom Kunden bestellt, z. B. für Plugins) auf `want` setzen: fehlende kommen
/// aus dem Vorrat des Nodes, überzählige (die höchsten) werden frei. Spiel-Ports bleiben unberührt.
pub async fn set_booked_ports(s: &AppState, id: Uuid, want: i64) -> crate::error::ApiResult<()> {
    use crate::error::ApiError;
    let (node_id,): (Uuid,) = sqlx::query_as("SELECT node_id FROM servers WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_one(&s.db).await?;
    ensure_for(s, want).await;
    let blocked = blocked_ports(s, node_id).await;
    let mut tx = s.db.begin().await?;
    let allocs = server_allocs(&mut tx, id).await?;
    let Some((_, ip, _, _, _)) = allocs.first().cloned() else { return Err(ApiError::Conflict("Server hat keinen Hauptport".into())) };
    let booked: Vec<Uuid> = allocs.iter().filter(|a| !a.3 && a.4.is_none()).map(|a| a.0).collect();
    let have = booked.len() as i64;
    if want == have {
        return Ok(());
    }
    if want > have {
        for _ in have..want {
            take_free(&mut tx, id, node_id, &ip, None, &blocked).await?.ok_or_else(|| ApiError::Conflict("Nicht genug freie Ports auf dem Node".into()))?;
        }
    } else {
        // Die zuletzt (höchsten) gebuchten zuerst freigeben.
        let drop: Vec<Uuid> = booked.iter().rev().take((have - want) as usize).copied().collect();
        sqlx::query("UPDATE allocations SET server_id = NULL, is_primary = false WHERE id = ANY($1)").bind(&drop).execute(&mut *tx).await?;
    }
    push_allocation(s, &mut tx, id, node_id, None).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{plan_port_vars, PortSource::*};

    fn v(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn plan() {
        // Fester Standardwert (8888): neuer Port – der gebuchte Port des Kunden wird nicht genommen.
        assert_eq!(plan_port_vars(&v(&[("RELIABLE_PORT", "8888")]), &[], &[25601]), vec![("RELIABLE_PORT".into(), New)]);
        // Schon zugeordnet → bleibt.
        assert_eq!(plan_port_vars(&v(&[("A_PORT", "1")]), &[("A_PORT".into(), 25600)], &[]), vec![("A_PORT".into(), Mine(25600))]);
        // Variable zeigt schon auf einen eigenen, freien Zusatzport (älterer Server) → übernehmen, aber nur einmal.
        assert_eq!(
            plan_port_vars(&v(&[("Q_PORT", "25601"), ("R_PORT", "25601")]), &[], &[25601]),
            vec![("Q_PORT".into(), Claim(25601)), ("R_PORT".into(), New)]
        );
    }
}
