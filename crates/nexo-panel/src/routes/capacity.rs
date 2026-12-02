//! Überbuchung und Verteilung der Gameserver auf die Nodes.
//!
//! **Überbuchung:** Je Node darf mehr RAM vergeben werden, als physisch vorhanden ist
//! (`overbook_percent`, 100 = keine). Gameserver nutzen ihren gebuchten RAM selten voll aus –
//! jeder Server bleibt trotzdem hart auf seinen eigenen RAM begrenzt (cgroups).
//!
//! **Empfehlung:** Das Panel misst alle 5 Minuten den echten RAM-Verbrauch und die CPU-Last
//! jedes Nodes. Daraus ergibt sich, wie viel vom gebuchten RAM wirklich genutzt wird (95. Perzentil
//! der letzten 7 Tage). Die empfohlene Überbuchung ist die, bei der ein voll gebuchter Node auf den
//! Zielverbrauch käme (z. B. 75 % des echten RAMs). Hohe CPU-Last verhindert Erhöhungen, knapper
//! RAM führt zu einer Senkung.
//!
//! **Automatisch:** Auf Wunsch setzt das Panel die Empfehlung selbst um – Senkungen sofort,
//! Erhöhungen vorsichtig (höchstens +10 Prozentpunkte pro Tag, nie über das eingestellte Maximum).
//!
//! **Verteilung:** „nacheinander auffüllen“ (immer den vollsten Node, der noch passt – weitere
//! Nodes bleiben leer, z. B. zum Abschalten oder für Wartung) oder „ausgleichend“ (der Node mit der
//! prozentual geringsten Belegung – alle Nodes sind ungefähr gleich voll).

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    // Unter /api/admin/settings → für API-Schlüssel gesperrt (wie alle Einstellungen).
    Router::new().route("/api/admin/settings/placement", get(get_settings).put(put_settings))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Placement {
    /// `fill` = nacheinander auffüllen, `balance` = ausgleichend.
    pub placement: String,
    /// Überbuchung automatisch anpassen.
    pub auto: bool,
    /// Höchste Überbuchung in Prozent (auch für die Automatik).
    pub max_percent: i32,
    /// Zielverbrauch des echten RAMs in Prozent bei voll gebuchtem Node.
    pub target_percent: i32,
    /// CPU darf bis zu diesem Anteil der Kerne vergeben werden (100 % = ein Kern je 100 % Limit).
    #[serde(default = "default_cpu_max")]
    pub cpu_max_percent: i32,
    /// Ab dieser echten CPU-Last (Mittel 30 Minuten) bekommt ein Node keine neuen Server.
    #[serde(default = "default_cpu_load")]
    pub cpu_load_limit: i32,
}

fn default_cpu_max() -> i32 {
    300
}
fn default_cpu_load() -> i32 {
    85
}

impl Default for Placement {
    fn default() -> Self {
        Self { placement: "balance".into(), auto: false, max_percent: 150, target_percent: 75, cpu_max_percent: 300, cpu_load_limit: 85 }
    }
}

pub async fn settings(s: &AppState) -> ApiResult<Placement> {
    let row: Option<(String, bool, i32, i32, i32, i32)> = sqlx::query_as(
        "SELECT placement, overbook_auto, overbook_max, overbook_target, cpu_overbook_max, cpu_load_limit FROM panel_settings WHERE tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    Ok(row
        .map(|(placement, auto, max_percent, target_percent, cpu_max_percent, cpu_load_limit)| Placement { placement, auto, max_percent, target_percent, cpu_max_percent, cpu_load_limit })
        .unwrap_or_default())
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Placement>> {
    Ok(Json(settings(&s).await?))
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(p): Json<Placement>) -> ApiResult<StatusCode> {
    if !matches!(p.placement.as_str(), "fill" | "balance") {
        return Err(bad("placement: fill oder balance"));
    }
    if !(100..=400).contains(&p.max_percent) || !(30..=95).contains(&p.target_percent) {
        return Err(bad("Maximum 100–400 %, Zielverbrauch 30–95 %"));
    }
    if !(100..=1000).contains(&p.cpu_max_percent) || !(30..=100).contains(&p.cpu_load_limit) {
        return Err(bad("CPU vergeben 100–1000 %, CPU-Lastgrenze 30–100 %"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, placement, overbook_auto, overbook_max, overbook_target, cpu_overbook_max, cpu_load_limit) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (tenant_id) DO UPDATE SET placement = $2, overbook_auto = $3, overbook_max = $4, overbook_target = $5, cpu_overbook_max = $6, cpu_load_limit = $7",
    )
    .bind(s.tenant_id)
    .bind(&p.placement)
    .bind(p.auto)
    .bind(p.max_percent)
    .bind(p.target_percent)
    .bind(p.cpu_max_percent)
    .bind(p.cpu_load_limit)
    .execute(&s.db)
    .await?;
    // Ein gesenktes Maximum gilt sofort für alle Nodes.
    sqlx::query("UPDATE nodes SET overbook_percent = $2 WHERE tenant_id = $1 AND overbook_percent > $2").bind(s.tenant_id).bind(p.max_percent).execute(&s.db).await?;
    s.audit(Some(admin.id), None, "settings.placement", json!(p)).await;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------ Empfehlung ---

/// Messwerte eines Nodes der letzten 7 Tage.
#[derive(Debug, Clone, Default)]
pub struct UsageStats {
    pub hours: f64,
    /// Echter RAM-Verbrauch je gebuchtem MB (95. Perzentil), nur bei nennenswerter Buchung.
    pub ratio_p95: Option<f64>,
    /// Echter RAM-Verbrauch in % des Hosts (95. Perzentil).
    pub mem_p95: f64,
    /// CPU-Last in % aller Kerne (95. Perzentil).
    pub load_p95: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Recommendation {
    /// `wait` (zu wenig Messwerte), `ok`, `raise`, `lower`.
    pub level: &'static str,
    pub percent: i32,
    pub text: String,
}

const MIN_HOURS: f64 = 6.0;
pub const AUTO_MIN_HOURS: f64 = 24.0;

/// Empfohlene Überbuchung für einen Node (rein rechnerisch, ohne Datenbank).
pub fn recommend(current: i32, physical_mb: i64, booked_mb: i64, st: Option<&UsageStats>, cfg: &Placement) -> Recommendation {
    let Some(st) = st.filter(|s| s.hours >= MIN_HOURS) else {
        let left = MIN_HOURS - st.map_or(0.0, |s| s.hours);
        return Recommendation { level: "wait", percent: current, text: format!("Sammle Messwerte – Empfehlung in ca. {} Std.", left.ceil().max(1.0)) };
    };
    let capacity = physical_mb * current as i64 / 100;
    let booked_share = booked_mb as f64 / capacity.max(1) as f64;
    // RAM wirklich knapp → sofort senken, egal wie viel gebucht ist.
    if st.mem_p95 >= 90.0 && current > 100 {
        let p = (current - 25).max(100);
        return Recommendation { level: "lower", percent: p, text: format!("RAM wird knapp: der Node nutzt zeitweise {:.0} % seines echten RAMs. Überbuchung auf {p} % senken.", st.mem_p95) };
    }
    // Wie viel vom gebuchten RAM wird genutzt? Erst ab 25 % Buchung aussagekräftig.
    let ideal = match st.ratio_p95.filter(|_| booked_mb * 4 >= physical_mb) {
        Some(r) if r > 0.0 => (((cfg.target_percent as f64 / r) / 5.0).floor() as i32 * 5).clamp(100, cfg.max_percent),
        _ => {
            return Recommendation { level: "ok", percent: current, text: "Noch zu wenig gebucht für eine Empfehlung.".into() };
        }
    };
    let used_pct = st.ratio_p95.unwrap_or(0.0) * 100.0;
    if ideal <= current - 10 {
        return Recommendation {
            level: "lower",
            percent: ideal,
            text: format!("Die Server nutzen {used_pct:.0} % ihres gebuchten RAMs – Überbuchung auf {ideal} % senken, damit der Node nicht volläuft."),
        };
    }
    if ideal >= current + 10 {
        if st.load_p95 >= 85.0 {
            return Recommendation { level: "ok", percent: current, text: format!("RAM ließe mehr zu, aber die CPU ist zeitweise zu {:.0} % ausgelastet – nicht erhöhen.", st.load_p95) };
        }
        let extra_gb = (physical_mb * (ideal - current) as i64 / 100) as f64 / 1024.0;
        if booked_share >= 0.75 {
            return Recommendation {
                level: "raise",
                percent: ideal,
                text: format!("Gut gebucht, aber wenig genutzt: die Server brauchen nur {used_pct:.0} % ihres gebuchten RAMs. Auf {ideal} % erhöhen – Platz für ca. {extra_gb:.0} GB weitere Server."),
            };
        }
        return Recommendation { level: "ok", percent: current, text: format!("Erhöhung auf bis zu {ideal} % wäre möglich, sobald der Node voller wird.") };
    }
    Recommendation { level: "ok", percent: current, text: "Überbuchung passt zur echten Auslastung.".into() }
}

/// Messwerte aller Nodes (letzte 7 Tage) in einer Abfrage.
pub async fn usage_stats(s: &AppState) -> ApiResult<HashMap<Uuid, UsageStats>> {
    type Row = (Uuid, f64, Option<f64>, Option<f64>, Option<f64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT u.node_id,
                EXTRACT(EPOCH FROM max(u.at) - min(u.at))::float8 / 3600,
                percentile_cont(0.95) WITHIN GROUP (ORDER BY u.mem_used_mb::float8 / NULLIF(u.booked_mb, 0)),
                percentile_cont(0.95) WITHIN GROUP (ORDER BY u.mem_used_mb::float8 * 100 / NULLIF(u.mem_total_mb, 0)),
                percentile_cont(0.95) WITHIN GROUP (ORDER BY u.load_percent::float8)
         FROM node_usage u JOIN nodes n ON n.id = u.node_id
         WHERE n.tenant_id = $1 AND u.at > now() - interval '7 days'
         GROUP BY u.node_id",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    Ok(rows.into_iter().map(|(id, hours, ratio, mem, load)| (id, UsageStats { hours, ratio_p95: ratio, mem_p95: mem.unwrap_or(0.0), load_p95: load.unwrap_or(0.0) })).collect())
}

// ------------------------------------------------------ Messen + Automatik ---

/// Alle 5 Minuten messen; stündlich alte Werte löschen und (falls an) automatisch anpassen.
pub async fn worker(s: AppState) {
    tokio::time::sleep(Duration::from_secs(30)).await;
    let mut round: u64 = 0;
    loop {
        sample(&s).await;
        if round.is_multiple_of(12) {
            let _ = sqlx::query("DELETE FROM node_usage WHERE at < now() - interval '14 days'").execute(&s.db).await;
            if let Err(e) = auto_adjust(&s).await {
                tracing::warn!("Automatische Überbuchung: {e}");
            }
        }
        round += 1;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

async fn sample(s: &AppState) {
    let nodes: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT n.id, COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT FROM nodes n WHERE n.tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let results = futures_util::future::join_all(nodes.iter().map(|(id, _)| {
        let s = s.clone();
        let id = *id;
        async move {
            let node = s.node(id).await.ok()?;
            tokio::time::timeout(Duration::from_secs(5), node.get::<Value>("/api/system")).await.ok()?.ok()
        }
    }))
    .await;
    for ((id, booked), sys) in nodes.into_iter().zip(results) {
        let Some(sys) = sys else { continue };
        let Some(u) = sys.get("usage") else { continue }; // ältere Node-Version
        let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let cpus = sys.get("host").map_or(1.0, |h| num(h, "cpus").max(1.0));
        let _ = sqlx::query("UPDATE nodes SET cpu_cores = $2 WHERE id = $1 AND cpu_cores <> $2").bind(id).bind(cpus as i32).execute(&s.db).await;
        let (total, used) = (num(u, "memory_total_mb"), num(u, "memory_used_mb"));
        if total <= 0.0 {
            continue;
        }
        let opt = |k: &str| u.get(k).and_then(Value::as_f64);
        let _ = sqlx::query(
            "INSERT INTO node_usage (node_id, mem_used_mb, mem_total_mb, booked_mb, load_percent, cpu_percent, disk_used_mb, disk_total_mb, net_rx_bytes, net_tx_bytes, mem_cache_mb)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(used as i32)
        .bind(total as i32)
        .bind(booked)
        .bind((num(u, "load1") / cpus * 100.0) as f32)
        .bind(opt("cpu_percent").map(|v| v as f32))
        .bind(opt("disk_used_mb").map(|v| v as i64))
        .bind(opt("disk_total_mb").filter(|v| *v > 0.0).map(|v| v as i64))
        .bind(opt("net_rx_bytes").map(|v| v as i64))
        .bind(opt("net_tx_bytes").map(|v| v as i64))
        .bind(opt("memory_cache_mb").map(|v| v as i32))
        .execute(&s.db)
        .await;
        // Platte des Nodes fast voll → Admins warnen (höchstens einmal am Tag pro Node).
        if let (Some(du), Some(dt)) = (opt("disk_used_mb"), opt("disk_total_mb").filter(|v| *v > 0.0)) {
            let pct = du * 100.0 / dt;
            if pct >= crate::routes::health::DISK_WARN {
                let name: Option<(String,)> = sqlx::query_as("SELECT name FROM nodes WHERE id = $1").bind(id).fetch_optional(&s.db).await.ok().flatten();
                let (used_s, total_s, pct_s) = (crate::notify::fmt_bytes((du as u64) << 20), crate::notify::fmt_bytes((dt as u64) << 20), format!("{pct:.0}"));
                let node = name.map(|n| n.0).unwrap_or_default();
                crate::notify::admin_event(s, crate::notify::Event::NodeDisk, Some(id), &[("node", node.as_str()), ("used", used_s.as_str()), ("total", total_s.as_str()), ("percent", pct_s.as_str())]).await;
            }
        }
    }
}

/// Empfehlungen umsetzen: Senken sofort, Erhöhen höchstens +10 Punkte pro Tag.
pub async fn auto_adjust(s: &AppState) -> ApiResult<()> {
    let cfg = settings(s).await?;
    if !cfg.auto {
        return Ok(());
    }
    let stats = usage_stats(s).await?;
    type Row = (Uuid, String, i32, i64, i64, bool);
    let nodes: Vec<Row> = sqlx::query_as(
        "SELECT n.id, n.name, n.overbook_percent, n.memory_mb, COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT,
                n.overbook_changed_at IS NULL OR n.overbook_changed_at < now() - interval '23 hours'
         FROM nodes n WHERE n.tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    for (id, name, current, physical, booked, may_raise) in nodes {
        let st = stats.get(&id).filter(|st| st.hours >= AUTO_MIN_HOURS);
        let Some(st) = st else { continue };
        let rec = recommend(current, physical, booked, Some(st), &cfg);
        let next = match rec.level {
            "lower" => rec.percent,
            "raise" if may_raise => rec.percent.min(current + 10),
            _ => continue,
        };
        if next == current {
            continue;
        }
        sqlx::query("UPDATE nodes SET overbook_percent = $2, overbook_changed_at = now() WHERE id = $1").bind(id).bind(next).execute(&s.db).await?;
        s.audit(None, None, "node.overbook.auto", json!({ "node": id, "name": name, "from": current, "to": next, "reason": rec.text })).await;
        tracing::info!(node = %name, from = current, to = next, "Überbuchung automatisch angepasst");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(hours: f64, ratio: f64, mem: f64, load: f64) -> UsageStats {
        UsageStats { hours, ratio_p95: Some(ratio), mem_p95: mem, load_p95: load }
    }

    #[test]
    fn recommendations() {
        let cfg = Placement::default(); // Ziel 75 %, max. 150 %
        // 32 GB, 100 %, voll gebucht, Server nutzen 40 % → 75/0,4 = 187 % → gedeckelt 150 %.
        let r = recommend(100, 32768, 30000, Some(&st(48.0, 0.40, 38.0, 30.0)), &cfg);
        assert_eq!((r.level, r.percent), ("raise", 150));
        // Wenig gebucht → nur Hinweis, keine Erhöhung.
        let r = recommend(100, 32768, 12000, Some(&st(48.0, 0.40, 15.0, 30.0)), &cfg);
        assert_eq!((r.level, r.percent), ("ok", 100));
        // CPU am Anschlag → nicht erhöhen.
        let r = recommend(100, 32768, 30000, Some(&st(48.0, 0.40, 38.0, 92.0)), &cfg);
        assert_eq!((r.level, r.percent), ("ok", 100));
        // Server nutzen 70 % bei 140 % Überbuchung → 75/0,7 = 107 → 105 % → senken.
        let r = recommend(140, 32768, 40000, Some(&st(48.0, 0.70, 85.0, 40.0)), &cfg);
        assert_eq!((r.level, r.percent), ("lower", 105));
        // Echter RAM über 90 % → sofort senken.
        let r = recommend(150, 32768, 45000, Some(&st(48.0, 0.5, 93.0, 40.0)), &cfg);
        assert_eq!((r.level, r.percent), ("lower", 125));
        // Zu wenig Messwerte.
        assert_eq!(recommend(100, 32768, 30000, Some(&st(2.0, 0.4, 38.0, 30.0)), &cfg).level, "wait");
        assert_eq!(recommend(100, 32768, 30000, None, &cfg).level, "wait");
        // Passt.
        let r = recommend(120, 32768, 36000, Some(&st(48.0, 0.6, 70.0, 40.0)), &cfg);
        assert_eq!((r.level, r.percent), ("ok", 120));
    }
}
