//! CPU-Klassen: Nodes werden nach Prozessortakt eingeteilt (Standard / Performance / High-End),
//! neue Gameserver landen auf einem Node der gebuchten Klasse.
//!
//! Der Takt kommt automatisch vom Node (Turbo laut cpufreq, sonst Modellname bzw. gemeldeter Takt);
//! Admins können die Klasse je Node auch fest setzen. Ohne gebuchte Klasse wählt das Panel die
//! schwächste passende Klasse – so bleiben starke Nodes für Kunden frei, die dafür bezahlen.
//! Abgeschaltet verhält sich das Panel wie ohne Klassen (Node mit dem meisten freien RAM).

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub const CLASSES: [&str; 3] = ["standard", "performance", "highend"];

pub fn router() -> Router<AppState> {
    // Unter /api/admin/settings → für API-Schlüssel gesperrt (wie alle Einstellungen).
    Router::new()
        .route("/api/admin/settings/cpu", get(get_settings).put(put_settings))
        .route("/api/admin/settings/cpu-limit", get(get_limit).put(put_limit))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuSettings {
    pub enabled: bool,
    pub mid_mhz: i32,
    pub high_mhz: i32,
    /// Gebuchte Klasse voll → auf stärkere Klasse ausweichen.
    pub upgrade: bool,
}

impl Default for CpuSettings {
    fn default() -> Self {
        Self { enabled: true, mid_mhz: 3500, high_mhz: 4500, upgrade: false }
    }
}

pub async fn settings(s: &AppState) -> ApiResult<CpuSettings> {
    let row: Option<(bool, i32, i32, bool)> =
        sqlx::query_as("SELECT cpu_classes, cpu_mid_mhz, cpu_high_mhz, cpu_upgrade FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    Ok(row.map(|(enabled, mid_mhz, high_mhz, upgrade)| CpuSettings { enabled, mid_mhz, high_mhz, upgrade }).unwrap_or_default())
}

/// Umgang mit „CPU 0 = unbegrenzt“.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuLimit {
    /// Server ohne CPU-Limit erlauben (sonst lehnen Panel, Shop und API das ab).
    pub allow_unlimited: bool,
    /// Ersatzwert für übernommene Server ohne Limit (100 = 1 Kern).
    pub default_percent: i32,
}

pub async fn limit(s: &AppState) -> ApiResult<CpuLimit> {
    let row: Option<(bool, i32)> =
        sqlx::query_as("SELECT cpu_allow_unlimited, cpu_default_percent FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    Ok(row.map(|(allow_unlimited, default_percent)| CpuLimit { allow_unlimited, default_percent }).unwrap_or(CpuLimit { allow_unlimited: false, default_percent: 200 }))
}

pub const UNLIMITED_OFF: &str = "CPU 0 (unbegrenzt) ist abgeschaltet – bitte ein CPU-Limit angeben (100 = 1 Kern). Freigeben lässt es sich unter Einstellungen → Server & Nodes → CPU-Limit.";

/// Prüft ein gewünschtes CPU-Limit (0 nur, wenn unbegrenzt erlaubt ist).
pub async fn check_cpu(s: &AppState, cpu_percent: i32) -> ApiResult<()> {
    if cpu_percent == 0 && !limit(s).await?.allow_unlimited {
        return Err(bad(UNLIMITED_OFF));
    }
    Ok(())
}

async fn get_limit(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let cfg = limit(&s).await?;
    let (unlimited,): (i64,) = sqlx::query_as("SELECT count(*) FROM servers WHERE tenant_id = $1 AND cpu_percent = 0").bind(s.tenant_id).fetch_one(&s.db).await?;
    Ok(Json(json!({ "settings": cfg, "unlimited_servers": unlimited })))
}

async fn put_limit(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(cfg): Json<CpuLimit>) -> ApiResult<StatusCode> {
    if !(10..=100_000).contains(&cfg.default_percent) {
        return Err(bad("Standard-CPU: 10–100000 %"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, cpu_allow_unlimited, cpu_default_percent) VALUES ($1, $2, $3)
         ON CONFLICT (tenant_id) DO UPDATE SET cpu_allow_unlimited = $2, cpu_default_percent = $3",
    )
    .bind(s.tenant_id)
    .bind(cfg.allow_unlimited)
    .bind(cfg.default_percent)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "settings.cpu_limit", json!(cfg)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Klasse eines Nodes: fest gesetzt oder nach Takt (unbekannter Takt → Standard).
pub fn class_of(mhz: i32, fixed: Option<&str>, cfg: &CpuSettings) -> &'static str {
    if let Some(c) = fixed.and_then(|f| CLASSES.iter().find(|c| **c == f)) {
        return c;
    }
    if mhz >= cfg.high_mhz {
        "highend"
    } else if mhz >= cfg.mid_mhz {
        "performance"
    } else {
        "standard"
    }
}

/// Klasse des Nodes `node` (fest gesetzt oder nach Takt).
pub async fn node_class(s: &AppState, node: Uuid, cfg: &CpuSettings) -> ApiResult<&'static str> {
    let (mhz, fixed): (i32, Option<String>) =
        sqlx::query_as("SELECT cpu_mhz, cpu_class FROM nodes WHERE id = $1 AND tenant_id = $2").bind(node).bind(s.tenant_id).fetch_optional(&s.db).await?.ok_or(ApiError::NotFound)?;
    Ok(class_of(mhz, fixed.as_deref(), cfg))
}

pub fn label(class: &str) -> &'static str {
    match class {
        "performance" => "Performance",
        "highend" => "High-End",
        _ => "Standard",
    }
}

fn rank(class: &str) -> i32 {
    CLASSES.iter().position(|c| *c == class).map_or(1, |p| p as i32 + 1)
}

/// Prüft eine angefragte Klasse (`None`/leer/`any` = beliebig).
pub fn parse_class(v: Option<&str>) -> ApiResult<Option<&'static str>> {
    match v.map(str::trim).filter(|v| !v.is_empty() && *v != "any") {
        None => Ok(None),
        Some(v) => CLASSES.iter().find(|c| **c == v).map(|c| Some(*c)).ok_or_else(|| bad("cpu_class: erlaubt sind standard, performance, highend")),
    }
}

/// Erkannten Prozessor eines Nodes speichern (aus `/api/system` des Nodes).
pub async fn record(s: &AppState, node_id: Uuid, system: &Value) {
    let host = system.get("host");
    let model: String = host.and_then(|h| h.get("cpu_model")).and_then(Value::as_str).unwrap_or("").chars().take(120).collect();
    let mhz = host.and_then(|h| h.get("cpu_mhz")).and_then(Value::as_i64).unwrap_or(0).clamp(0, 20_000) as i32;
    if model.is_empty() && mhz == 0 {
        return; // ältere Node-Version ohne Erkennung
    }
    let _ = sqlx::query("UPDATE nodes SET cpu_model = $3, cpu_mhz = $4 WHERE id = $1 AND tenant_id = $2 AND (cpu_model <> $3 OR cpu_mhz <> $4)")
        .bind(node_id)
        .bind(s.tenant_id)
        .bind(model)
        .bind(mhz)
        .execute(&s.db)
        .await;
}

/// Node für einen neuen Server wählen: genug freier RAM (inkl. Überbuchung) und Ports, nicht in
/// Wartung; mit CPU-Klassen zusätzlich die gebuchte Klasse (bzw. ohne Angabe die schwächste
/// passende). Innerhalb der Klasse entscheidet die Verteilung: `fill` = vollster Node, der noch
/// passt (nacheinander auffüllen), sonst der prozentual leerste (ausgleichend).
/// Vergebene CPU eines Servers für die Platzierung: sein Limit, ohne Limit wie ein ganzer Kern.
pub const CPU_BOOKED_SQL: &str = "COALESCE((SELECT sum(CASE WHEN v.cpu_percent > 0 THEN v.cpu_percent ELSE 100 END) FROM servers v WHERE v.node_id = n.id), 0)";
/// Echte CPU-Last eines Nodes: Mittel der letzten 30 Minuten (CPU-Auslastung, sonst Load).
pub const CPU_LOAD30_SQL: &str = "(SELECT avg(COALESCE(u.cpu_percent, u.load_percent))::float8 FROM node_usage u WHERE u.node_id = n.id AND u.at > now() - interval '30 minutes')";

#[allow(clippy::too_many_arguments)]
pub async fn pick_node(s: &AppState, memory_mb: i64, cpu_percent: i64, ports: i64, wanted: Option<&str>, cfg: &CpuSettings, placement: &crate::routes::capacity::Placement) -> ApiResult<Uuid> {
    pick_node_except(s, memory_mb, cpu_percent, ports, wanted, cfg, placement, None).await
}

/// Wie `pick_node`, aber ohne den Node `exclude` (z. B. der aktuelle Node beim Umzug).
#[allow(clippy::too_many_arguments)]
pub async fn pick_node_except(s: &AppState, memory_mb: i64, cpu_percent: i64, ports: i64, wanted: Option<&str>, cfg: &CpuSettings, placement: &crate::routes::capacity::Placement, exclude: Option<Uuid>) -> ApiResult<Uuid> {
    let fill = placement.placement == "fill";
    let wanted_rank = wanted.filter(|_| cfg.enabled).map(rank);
    let need_cpu = if cpu_percent > 0 { cpu_percent } else { 100 };
    // CPU: genug unvergebene CPU (Kernzahl unbekannt → nicht prüfbar) und keine Dauerlast über der Grenze.
    let row: Option<(Uuid,)> = sqlx::query_as(&format!(
        "WITH c AS (
            SELECT n.id,
                   GREATEST(n.memory_mb * n.overbook_percent / 100, 1) AS capacity,
                   COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0) AS booked,
                   n.cpu_cores::BIGINT * $10 AS cpu_capacity,
                   {CPU_BOOKED_SQL} AS cpu_booked,
                   {CPU_LOAD30_SQL} AS load30,
                   (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL) AS ports_free,
                   CASE COALESCE(n.cpu_class, CASE WHEN n.cpu_mhz >= $5 THEN 'highend' WHEN n.cpu_mhz >= $4 THEN 'performance' ELSE 'standard' END)
                        WHEN 'standard' THEN 1 WHEN 'performance' THEN 2 ELSE 3 END AS rank
            FROM nodes n WHERE n.tenant_id = $1 AND NOT n.maintenance AND NOT (n.id = ANY($14))
         )
         SELECT id FROM c
         WHERE capacity - booked >= $2 AND ports_free >= $3 AND ($13::uuid IS NULL OR id <> $13)
           AND ($6::int IS NULL OR rank = $6 OR ($7 AND rank > $6))
           AND (cpu_capacity = 0 OR cpu_booked + $11 <= cpu_capacity)
           AND (load30 IS NULL OR load30 < $12)
         ORDER BY CASE WHEN NOT $8 THEN 0 WHEN $6::int IS NULL THEN rank ELSE rank - $6 END,
                  CASE WHEN $9 THEN -GREATEST(booked::float8 / capacity, CASE WHEN cpu_capacity > 0 THEN cpu_booked::float8 / cpu_capacity ELSE 0 END)
                       ELSE GREATEST((booked + $2)::float8 / capacity, CASE WHEN cpu_capacity > 0 THEN (cpu_booked + $11)::float8 / cpu_capacity ELSE 0 END) END,
                  capacity - booked DESC, id
         LIMIT 1",
    ))
    .bind(s.tenant_id)
    .bind(memory_mb)
    .bind(ports)
    .bind(cfg.mid_mhz)
    .bind(cfg.high_mhz)
    .bind(wanted_rank)
    .bind(cfg.upgrade)
    .bind(cfg.enabled)
    .bind(fill)
    .bind(placement.cpu_max_percent as i64)
    .bind(need_cpu)
    .bind(placement.cpu_load_limit as f64)
    .bind(exclude)
    // Früher: Nodes über dem Lizenzlimit (seit der Open-Source-Version immer leer).
    .bind(Vec::<Uuid>::new())
    .fetch_optional(&s.db)
    .await?;
    if let Some(r) = row {
        return Ok(r.0);
    }
    Err(ApiError::Conflict(why_no_node(s, memory_mb, need_cpu, ports, wanted, cfg, placement).await))
}

/// Wartung, RAM-Kapazität, gebucht, CPU-Kapazität, CPU gebucht, freie Ports, alle Ports, Last (30 Min)
type NodeFit = (bool, i64, i64, i64, i64, i64, i64, Option<f64>);

/// Probleme eines bestimmten Nodes für einen Server dieser Größe (leer = passt).
pub async fn node_problems(s: &AppState, node: Uuid, memory_mb: i64, cpu_percent: i64, ports: i64, placement: &crate::routes::capacity::Placement) -> ApiResult<Vec<String>> {
    let need_cpu = if cpu_percent > 0 { cpu_percent } else { 100 };
    let r: Option<NodeFit> = sqlx::query_as(&format!(
        "SELECT n.maintenance, GREATEST(n.memory_mb * n.overbook_percent / 100, 1)::BIGINT,
                COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT,
                n.cpu_cores::BIGINT * $3, {CPU_BOOKED_SQL}::BIGINT,
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL),
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id),
                {CPU_LOAD30_SQL}
         FROM nodes n WHERE n.id = $1 AND n.tenant_id = $2"
    ))
    .bind(node)
    .bind(s.tenant_id)
    .bind(placement.cpu_max_percent as i64)
    .fetch_optional(&s.db)
    .await?;
    let Some((maintenance, cap, booked, cpu_cap, cpu_booked, free_ports, all_ports, load30)) = r else { return Err(ApiError::NotFound) };
    let mut why = Vec::new();
    if maintenance {
        why.push("im Wartungsmodus".into());
    }
    if free_ports < ports {
        why.push(if all_ports == 0 { "keine Ports zugewiesen".to_string() } else { format!("keine freien Ports ({free_ports} frei, {ports} nötig)") });
    }
    if cap - booked < memory_mb {
        why.push(format!("nur {} MB RAM frei, {memory_mb} MB nötig", (cap - booked).max(0)));
    }
    if cpu_cap > 0 && cpu_booked + need_cpu > cpu_cap {
        why.push(format!("nur {} % CPU frei, {need_cpu} % nötig", (cpu_cap - cpu_booked).max(0)));
    }
    if let Some(l) = load30.filter(|l| *l >= placement.cpu_load_limit as f64) {
        why.push(format!("CPU-Last zu hoch ({l:.0} %)"));
    }
    Ok(why)
}

type NodeCheck = (String, bool, i64, i64, i64, i64, i64, i64, Option<f64>, i32, Option<String>);

/// Warum kein Node passt – pro Node der genaue Grund (statt „RAM, CPU und Ports“ auf einmal).
async fn why_no_node(s: &AppState, memory_mb: i64, need_cpu: i64, ports: i64, wanted: Option<&str>, cfg: &CpuSettings, placement: &crate::routes::capacity::Placement) -> String {
    let rows: Vec<NodeCheck> = sqlx::query_as(&format!(
        "SELECT n.name, n.maintenance,
                GREATEST(n.memory_mb * n.overbook_percent / 100, 1)::BIGINT,
                COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT,
                n.cpu_cores::BIGINT * $2, {CPU_BOOKED_SQL}::BIGINT,
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL),
                (SELECT count(*) FROM allocations a WHERE a.node_id = n.id),
                {CPU_LOAD30_SQL}, n.cpu_mhz, n.cpu_class
         FROM nodes n WHERE n.tenant_id = $1 ORDER BY n.name"
    ))
    .bind(s.tenant_id)
    .bind(placement.cpu_max_percent as i64)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    if rows.is_empty() {
        return "Es ist noch kein Node verbunden – unter „Nodes“ einen Node hinzufügen".into();
    }
    let wanted = wanted.filter(|_| cfg.enabled);
    let mut reasons = Vec::new();
    for (name, maintenance, cap, booked, cpu_cap, cpu_booked, free_ports, all_ports, load30, mhz, fixed) in rows {
        let class = class_of(mhz, fixed.as_deref(), cfg);
        let mut why = Vec::new();
        if let Some(w) = wanted {
            if rank(class) < rank(w) || (rank(class) > rank(w) && !cfg.upgrade) {
                why.push(format!("CPU-Klasse {} statt {}", label(class), label(w)));
            }
        }
        if maintenance {
            why.push("im Wartungsmodus".into());
        }
        if free_ports < ports {
            why.push(if all_ports == 0 { "keine Ports zugewiesen – unter Nodes → Ports hinzufügen".into() } else { format!("keine freien Ports ({free_ports} von {all_ports} frei, {ports} nötig)") });
        }
        if cap - booked < memory_mb {
            why.push(format!("nur {} MB RAM frei, {memory_mb} MB nötig", (cap - booked).max(0)));
        }
        if cpu_cap > 0 && cpu_booked + need_cpu > cpu_cap {
            why.push(format!("nur {} % CPU frei, {need_cpu} % nötig", (cpu_cap - cpu_booked).max(0)));
        }
        if let Some(l) = load30.filter(|l| *l >= placement.cpu_load_limit as f64) {
            why.push(format!("CPU-Last zu hoch ({l:.0} %, Grenze {} %)", placement.cpu_load_limit));
        }
        if !why.is_empty() {
            reasons.push(format!("{name}: {}", why.join(", ")));
        }
    }
    format!("Kein passender Node gefunden – {}", reasons.join(" · "))
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let cfg = settings(&s).await?;
    // Wie viele Nodes je Klasse (inkl. Wartung, für die Übersicht).
    let nodes: Vec<(i32, Option<String>)> = sqlx::query_as("SELECT cpu_mhz, cpu_class FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?;
    let mut counts = serde_json::Map::new();
    for c in CLASSES {
        counts.insert(c.into(), json!(nodes.iter().filter(|(mhz, fixed)| class_of(*mhz, fixed.as_deref(), &cfg) == c).count()));
    }
    Ok(Json(json!({ "settings": cfg, "nodes_per_class": counts })))
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(cfg): Json<CpuSettings>) -> ApiResult<StatusCode> {
    if !(500..=10_000).contains(&cfg.mid_mhz) || !(500..=10_000).contains(&cfg.high_mhz) || cfg.high_mhz <= cfg.mid_mhz {
        return Err(bad("Takt-Grenzen: 500–10000 MHz, High-End muss über Performance liegen"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, cpu_classes, cpu_mid_mhz, cpu_high_mhz, cpu_upgrade) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (tenant_id) DO UPDATE SET cpu_classes = $2, cpu_mid_mhz = $3, cpu_high_mhz = $4, cpu_upgrade = $5",
    )
    .bind(s.tenant_id)
    .bind(cfg.enabled)
    .bind(cfg.mid_mhz)
    .bind(cfg.high_mhz)
    .bind(cfg.upgrade)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "settings.cpu_classes", json!(cfg)).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_by_clock_or_fixed() {
        let cfg = CpuSettings::default();
        assert_eq!(class_of(2450, None, &cfg), "standard");
        assert_eq!(class_of(0, None, &cfg), "standard", "unbekannter Takt");
        assert_eq!(class_of(3700, None, &cfg), "performance");
        assert_eq!(class_of(5700, None, &cfg), "highend");
        assert_eq!(class_of(2000, Some("highend"), &cfg), "highend", "fest gesetzt");
        assert_eq!(class_of(5700, Some("unsinn"), &cfg), "highend");
        assert!(parse_class(Some("turbo")).is_err());
        assert_eq!(parse_class(Some("any")).unwrap(), None);
        assert_eq!(parse_class(Some("performance")).unwrap(), Some("performance"));
    }
}
