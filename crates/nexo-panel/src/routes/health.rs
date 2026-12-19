//! Gesundheitsübersicht für Hoster: alle Nodes auf einen Blick (RAM, CPU, Platte, Netz, Version)
//! plus Panel-Checks (Datenbank-Sicherung, Backups) und eine Liste von Warnungen.

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

/// Ab diesem Füllstand (%) warnt die Übersicht und es geht eine Benachrichtigung an die Admins.
pub const DISK_WARN: f64 = 85.0;
const DISK_CRIT: f64 = 95.0;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/admin/health", get(health)).route("/api/admin/health/nodes/{id}", get(history))
}

/// „0.1.10“ > „0.1.9“
pub fn older(a: &str, b: &str) -> bool {
    let p = |v: &str| v.trim_start_matches('v').split(['.', '-']).take(3).map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    p(a) < p(b)
}

fn warn(level: &str, text: String, link: &str) -> Value {
    json!({ "level": level, "text": text, "link": link })
}

/// Statistisches Dateisystem (Gesamt, belegt) in MB für einen Pfad des Panel-Hosts.
fn disk_mb(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: gültiger, nullterminierter Pfad und ein vollständig initialisierter Puffer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let f = st.f_frsize as u64;
    let total = st.f_blocks as u64 * f;
    Some((total >> 20, total.saturating_sub(st.f_bfree as u64 * f) >> 20))
}

async fn health(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let panel_version = nexo_common::VERSION;
    let mut warnings: Vec<Value> = Vec::new();

    // ---------------- Nodes ----------------
    type NodeRow = (Uuid, String, bool, i64, i64);
    let rows: Vec<NodeRow> = sqlx::query_as(
        "SELECT n.id, n.name, n.maintenance, (SELECT count(*) FROM servers v WHERE v.node_id = n.id), COALESCE((SELECT sum(memory_mb) FROM servers v WHERE v.node_id = n.id), 0)::BIGINT
         FROM nodes n WHERE n.tenant_id = $1 ORDER BY n.name",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let live = futures_util::future::join_all(rows.iter().map(|(id, ..)| {
        let s = s.clone();
        let id = *id;
        async move {
            let (sys, st) = tokio::join!(s.node_timed::<Value>(id, "/api/system", Duration::from_secs(4)), s.node_status(id));
            Some((sys.ok()?, st))
        }
    }))
    .await;
    // Netz-Durchsatz aus den letzten zwei Messungen.
    let rates: Vec<(Uuid, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT node_id,
                (first_value(net_rx_bytes) OVER w - nth_value(net_rx_bytes, 2) OVER w)::float8 / NULLIF(EXTRACT(EPOCH FROM first_value(at) OVER w - nth_value(at, 2) OVER w), 0),
                (first_value(net_tx_bytes) OVER w - nth_value(net_tx_bytes, 2) OVER w)::float8 / NULLIF(EXTRACT(EPOCH FROM first_value(at) OVER w - nth_value(at, 2) OVER w), 0)
         FROM node_usage WHERE at > now() - interval '20 minutes'
         WINDOW w AS (PARTITION BY node_id ORDER BY at DESC ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let mut nodes = Vec::new();
    for ((id, name, maintenance, servers, booked), live) in rows.into_iter().zip(live) {
        let link = "/admin/nodes";
        let Some((sys, status)) = live else {
            warnings.push(warn("critical", format!("Node „{name}“ ist nicht erreichbar"), link));
            nodes.push(json!({ "id": id, "name": name, "online": false, "maintenance": maintenance, "servers": servers }));
            continue;
        };
        let u = sys.get("usage").cloned().unwrap_or(Value::Null);
        let f = |k: &str| u.get(k).and_then(Value::as_f64);
        let version = sys.get("version").and_then(Value::as_str).unwrap_or("?").to_string();
        let cpus = sys.pointer("/host/cpus").and_then(Value::as_f64).unwrap_or(1.0).max(1.0);
        let running = status.as_ref().map_or(0, |l| l.iter().filter(|v| v.get("state").and_then(Value::as_str) == Some("running")).count());
        let (mem_used, mem_total) = (f("memory_used_mb").unwrap_or(0.0), f("memory_total_mb").unwrap_or(0.0));
        let (disk_used, disk_total) = (f("disk_used_mb"), f("disk_total_mb").filter(|t| *t > 0.0));
        let load_pct = f("load1").unwrap_or(0.0) / cpus * 100.0;
        let rate = rates.iter().find(|r| r.0 == id);

        if let (Some(du), Some(dt)) = (disk_used, disk_total) {
            let pct = du * 100.0 / dt;
            if pct >= DISK_CRIT {
                warnings.push(warn("critical", format!("Platte von „{name}“ ist zu {pct:.0} % voll"), link));
            } else if pct >= DISK_WARN {
                warnings.push(warn("warn", format!("Platte von „{name}“ ist zu {pct:.0} % voll"), link));
            }
        }
        if mem_total > 0.0 && mem_used * 100.0 / mem_total >= 92.0 {
            warnings.push(warn("warn", format!("Arbeitsspeicher von „{name}“ ist zu {:.0} % belegt", mem_used * 100.0 / mem_total), link));
        }
        if load_pct >= 150.0 {
            warnings.push(warn("warn", format!("„{name}“ ist stark ausgelastet (Last {:.0} % der Kerne)", load_pct), link));
        }
        if older(&version, panel_version) {
            warnings.push(warn("warn", format!("„{name}“ läuft mit Version {version}, das Panel mit {panel_version} – bitte aktualisieren"), "/admin/settings/updates"));
        }
        if sys.get("apparmor").and_then(Value::as_bool) == Some(false) {
            warnings.push(warn("warn", format!("Auf „{name}“ fehlt AppArmor (zusätzlicher Schutz der Gameserver)"), link));
        }
        if maintenance {
            warnings.push(warn("info", format!("„{name}“ ist im Wartungsmodus – keine neuen Server"), link));
        }
        if let Some(fw) = sys.get("firewall").and_then(Value::as_str).filter(|f| *f != "none") {
            warnings.push(warn("info", format!("Auf „{name}“ ist eine Firewall ({fw}) aktiv – Spielerports müssen freigegeben sein"), link));
        }
        // Server-Ports, die der Node selbst braucht oder ein anderes Programm des Hosts belegt
        // (im Host-Netz-Modus lauschen die Gameserver selbst auf dem Host – dort nur die festen).
        let nums = |k: &str| sys.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_i64).map(|p| p as i32).collect::<Vec<i32>>();
        let mut busy = nums("reserved_ports");
        if sys.get("network_mode").and_then(Value::as_str) != Some("host") {
            busy.extend(nums("listen_ports"));
        }
        // Schlafende Server: dort lauscht der Node selbst auf dem Port (zum Aufwecken) – das ist gewollt.
        let sleeping: Vec<Uuid> = status
            .iter()
            .flat_map(|l| l.iter())
            .filter(|v| v.get("sleeping").and_then(Value::as_bool) == Some(true))
            .filter_map(|v| v.get("id")?.as_str()?.parse().ok())
            .collect();
        let hits: Vec<(String, i32)> = sqlx::query_as(
            "SELECT v.name, a.port FROM allocations a JOIN servers v ON v.id = a.server_id
             WHERE a.node_id = $1 AND a.port = ANY($2) AND NOT (v.id = ANY($3)) ORDER BY a.port LIMIT 5",
        )
        .bind(id)
        .bind(&busy)
        .bind(&sleeping)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        for (server, port) in hits {
            warnings.push(warn(
                "critical",
                format!("Port {port} von „{server}“ ist auf „{name}“ schon von einem anderen Programm belegt – unter Nodes → Ports „Neu vergeben“ klicken"),
                link,
            ));
        }
        nodes.push(json!({
            "id": id, "name": name, "online": true, "maintenance": maintenance, "version": version, "outdated": older(&version, panel_version),
            "servers": servers, "running": running, "booked_mb": booked, "cpus": cpus,
            "memory": { "used_mb": mem_used, "total_mb": mem_total, "cache_mb": f("memory_cache_mb") },
            "cpu_percent": f("cpu_percent"), "load_percent": (load_pct * 10.0).round() / 10.0,
            "disk": { "used_mb": disk_used, "total_mb": disk_total },
            "net": { "rx_bps": rate.and_then(|r| r.1).map(|v| v.max(0.0)), "tx_bps": rate.and_then(|r| r.2).map(|v| v.max(0.0)) },
            "uptime_secs": f("uptime_secs"),
        }));
    }

    // ---------------- Panel ----------------
    type DbRow = (bool, Option<DateTime<Utc>>, Option<String>);
    let db: Option<DbRow> = sqlx::query_as("SELECT dbbackup_enabled, dbbackup_last_at, dbbackup_last_error FROM panel_settings WHERE tenant_id = $1")
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let (db_enabled, db_last, db_error) = db.unwrap_or((true, None, None));
    if !db_enabled {
        warnings.push(warn("warn", "Die tägliche Sicherung der Panel-Datenbank ist ausgeschaltet".into(), "/admin/settings/backups"));
    } else if let Some(e) = &db_error {
        warnings.push(warn("critical", format!("Letzte Sicherung der Panel-Datenbank fehlgeschlagen: {e}"), "/admin/settings/backups"));
    } else if db_last.map_or(installed_at(&s).await.is_some_and(|t| Utc::now() - t > chrono::Duration::hours(36)), |t| Utc::now() - t > chrono::Duration::hours(36)) {
        // Noch nie gesichert zählt erst ab der Einrichtung – ein neues Panel ist nicht „seit 36 Stunden ungesichert“.
        warnings.push(warn("warn", "Die Panel-Datenbank wurde seit über 36 Stunden nicht gesichert".into(), "/admin/settings/backups"));
    }
    let (failed_backups, failed_uploads): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE b.state = 'failed'), count(*) FILTER (WHERE b.remote_state = 'failed')
         FROM backups b JOIN servers v ON v.id = b.server_id WHERE v.tenant_id = $1 AND b.created_at > now() - interval '24 hours'",
    )
    .bind(s.tenant_id)
    .fetch_one(&s.db)
    .await?;
    if failed_backups > 0 {
        warnings.push(warn("warn", format!("{failed_backups} Backups sind in den letzten 24 Stunden fehlgeschlagen"), "/admin/servers"));
    }
    if failed_uploads > 0 {
        warnings.push(warn("warn", format!("{failed_uploads} Backups konnten nicht in den externen Speicher hochgeladen werden"), "/admin/settings/backups"));
    }
    let mail = crate::mail::config(&s).await.is_some();
    if !mail {
        warnings.push(warn("info", "Kein E-Mail-Versand eingerichtet – keine Benachrichtigungen und kein „Passwort vergessen“".into(), "/admin/settings/mail"));
    }
    let panel_disk = disk_mb(&s.cfg.state_dir);
    if let Some((t, u)) = panel_disk.filter(|(t, _)| *t > 0) {
        let pct = u as f64 * 100.0 / t as f64;
        if pct >= DISK_WARN {
            warnings.push(warn(if pct >= DISK_CRIT { "critical" } else { "warn" }, format!("Platte des Panel-Servers ist zu {pct:.0} % voll"), "/admin/settings/backups"));
        }
    }
    // Ports: ohne freie Ports lässt sich auf dem Node kein Server anlegen.
    let auto_ports = crate::routes::ports::settings(&s).await.auto;
    let port_rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT n.name, (SELECT count(*) FROM allocations a WHERE a.node_id = n.id AND a.server_id IS NULL), (SELECT count(*) FROM allocations a WHERE a.node_id = n.id)
         FROM nodes n WHERE n.tenant_id = $1 AND NOT n.maintenance",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (name, free, total) in port_rows {
        if free == 0 {
            let hint = if auto_ports { "Portbereich unter Einstellungen → Server & Nodes erweitern" } else { "unter Nodes → Ports hinzufügen oder automatische Vergabe einschalten" };
            let what = if total == 0 { "hat keine Ports" } else { "hat keine freien Ports mehr" };
            warnings.push(warn("warn", format!("„{name}“ {what} – {hint}"), if auto_ports { "/admin/settings/servers" } else { "/admin/nodes" }));
        }
    }
    // Doppelt vergebene Ports: zwei Server mit derselben Portnummer auf derselben (oder „allen“)
    // Adressen eines Nodes – nur einer davon ist für Spieler erreichbar.
    let doubles: Vec<(String, i32, String, String)> = sqlx::query_as(&format!(
        "SELECT n.name, a.port, va.name, vb.name FROM allocations a
         JOIN allocations b ON {} AND b.id > a.id
         JOIN servers va ON va.id = a.server_id JOIN servers vb ON vb.id = b.server_id
         JOIN nodes n ON n.id = a.node_id
         WHERE n.tenant_id = $1 AND a.server_id <> b.server_id ORDER BY n.name, a.port LIMIT 10",
        crate::routes::ports::OVERLAP_SQL
    ))
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (node, port, a, b) in doubles {
        warnings.push(warn(
            "critical",
            format!("Port {port} auf „{node}“ ist doppelt vergeben („{a}“ und „{b}“) – unter Nodes → Ports bei einem der beiden „Neu vergeben“ klicken"),
            "/admin/nodes",
        ));
    }
    let order = |l: &str| match l {
        "critical" => 0,
        "warn" => 1,
        _ => 2,
    };
    warnings.sort_by_key(|w| order(w["level"].as_str().unwrap_or("")));

    let (servers, users): (i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM servers WHERE tenant_id = $1), (SELECT count(*) FROM users WHERE tenant_id = $1)")
        .bind(s.tenant_id)
        .fetch_one(&s.db)
        .await?;
    Ok(Json(json!({
        "panel": {
            "version": panel_version, "mail": mail, "servers": servers, "users": users,
            "db_backup": { "enabled": db_enabled, "last_at": db_last, "error": db_error },
            "disk": panel_disk.map(|(t, u)| json!({ "total_mb": t, "used_mb": u })),
            "memory": host_memory().map(|(t, u)| json!({ "total_mb": t, "used_mb": u })),
            "cpu_percent": host_cpu_percent().await,
            "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        },
        "nodes": nodes,
        "warnings": warnings,
    })))
}

/// RAM des Panel-Servers (gesamt, echt belegt) in MB aus /proc/meminfo.
fn host_memory() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |key: &str| text.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok());
    let (total, avail) = (kb("MemTotal:")?, kb("MemAvailable:")?);
    Some((total / 1024, total.saturating_sub(avail) / 1024))
}

fn cpu_times() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let v: Vec<u64> = text.lines().next()?.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    let idle = v.get(3)? + v.get(4).copied().unwrap_or(0);
    Some((v.iter().sum(), idle))
}

/// CPU-Auslastung des Panel-Servers in Prozent: Abstand zur letzten Abfrage, beim ersten Mal kurz messen.
async fn host_cpu_percent() -> Option<f64> {
    static LAST: std::sync::Mutex<Option<(u64, u64, std::time::Instant)>> = std::sync::Mutex::new(None);
    let prev = *LAST.lock().unwrap();
    let prev = match prev {
        Some(p) if p.2.elapsed() < std::time::Duration::from_secs(600) => (p.0, p.1),
        _ => {
            let first = cpu_times()?;
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            first
        }
    };
    let now = cpu_times()?;
    *LAST.lock().unwrap() = Some((now.0, now.1, std::time::Instant::now()));
    let (dt, di) = (now.0.saturating_sub(prev.0), now.1.saturating_sub(prev.1));
    (dt > 0).then(|| ((dt.saturating_sub(di)) as f64 / dt as f64 * 1000.0).round() / 10.0)
}

#[derive(Deserialize)]
struct HistQ {
    #[serde(default)]
    range: String,
}

/// Verlauf eines Nodes: 24 h (5-Minuten-Werte) oder 7 Tage (stündlich).
async fn history(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<HistQ>) -> ApiResult<Json<Value>> {
    let week = match q.range.as_str() {
        "" | "24h" => false,
        "7d" => true,
        _ => return Err(bad("Zeitraum: 24h oder 7d")),
    };
    let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    ok.ok_or(crate::error::ApiError::NotFound)?;
    type Row = (DateTime<Utc>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>);
    let rows: Vec<Row> = sqlx::query_as(if week {
        "SELECT date_trunc('hour', at), avg(mem_used_mb * 100.0 / NULLIF(mem_total_mb, 0))::float8, avg(cpu_percent)::float8,
                avg(disk_used_mb * 100.0 / NULLIF(disk_total_mb, 0))::float8,
                ((max(net_rx_bytes) - min(net_rx_bytes)) / NULLIF(EXTRACT(EPOCH FROM max(at) - min(at)), 0))::float8,
                ((max(net_tx_bytes) - min(net_tx_bytes)) / NULLIF(EXTRACT(EPOCH FROM max(at) - min(at)), 0))::float8,
                avg(mem_cache_mb * 100.0 / NULLIF(mem_total_mb, 0))::float8
         FROM node_usage WHERE node_id = $1 AND at > now() - interval '7 days' GROUP BY 1 ORDER BY 1"
    } else {
        "SELECT at, (mem_used_mb * 100.0 / NULLIF(mem_total_mb, 0))::float8, cpu_percent::float8, (disk_used_mb * 100.0 / NULLIF(disk_total_mb, 0))::float8,
                ((net_rx_bytes - lag(net_rx_bytes) OVER w) / NULLIF(EXTRACT(EPOCH FROM at - lag(at) OVER w), 0))::float8,
                ((net_tx_bytes - lag(net_tx_bytes) OVER w) / NULLIF(EXTRACT(EPOCH FROM at - lag(at) OVER w), 0))::float8,
                (mem_cache_mb * 100.0 / NULLIF(mem_total_mb, 0))::float8
         FROM node_usage WHERE node_id = $1 AND at > now() - interval '24 hours' WINDOW w AS (ORDER BY at) ORDER BY at"
    })
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let r1 = |v: Option<f64>| v.map(|x| (x * 10.0).round() / 10.0);
    Ok(Json(json!({
        "range": if week { "7d" } else { "24h" },
        // Negative Raten (Zähler nach Neustart zurückgesetzt) werden ausgelassen.
        "points": rows.into_iter().map(|(at, mem, cpu, disk, rx, tx, cache)| json!({
            "at": at, "mem": r1(mem), "cache": r1(cache), "cpu": r1(cpu), "disk": r1(disk),
            "rx": rx.filter(|v| *v >= 0.0).map(f64::round), "tx": tx.filter(|v| *v >= 0.0).map(f64::round),
        })).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::older("0.1.4", "0.1.5") && super::older("0.1.9", "0.1.10") && !super::older("0.2.0", "0.1.10") && !super::older("0.1.5", "0.1.5"));
    }
}

/// Wann das Panel eingerichtet wurde (Ende des Einrichtungsassistenten)
async fn installed_at(s: &AppState) -> Option<DateTime<Utc>> {
    sqlx::query_scalar::<_, Option<DateTime<Utc>>>("SELECT completed_at FROM setup_state WHERE id = 1").fetch_optional(&s.db).await.ok().flatten().flatten()
}
