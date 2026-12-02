//! Verlauf von RAM/CPU/Speicher pro Server (24 h / 7 Tage) und Upgrade-Hinweis,
//! wenn ein Server dauerhaft an seiner RAM-Grenze läuft (mit Link zum Shop des Hosters).

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiResult},
    routes::servers::access,
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/servers/{id}/usage", get(usage)).route("/api/admin/upgrade-url", get(get_url).put(put_url))
}

/// Alle 5 Minuten die Werte laufender Server speichern; täglich prüfen, ob einer dauerhaft am Limit ist.
pub async fn sampler(s: AppState) {
    let mut last_check = std::time::Instant::now();
    let mut last_purge: Option<std::time::Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(300)).await;
        let nodes: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
        let now = Utc::now();
        // Alle Messwerte sammeln und in einem Rutsch speichern (statt einer Abfrage je Server).
        let (mut ids, mut mems, mut cpus, mut disks) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let lists = futures_util::future::join_all(nodes.iter().map(|(nid,)| s.node_status(*nid))).await;
        for list in lists.into_iter().flatten() {
            for v in list.iter() {
                if v["state"] != "running" {
                    continue;
                }
                let Some(id) = v["id"].as_str().and_then(|i| i.parse::<Uuid>().ok()) else { continue };
                ids.push(id);
                mems.push((v.pointer("/stats/memory_bytes").and_then(Value::as_u64).unwrap_or(0) >> 20) as i32);
                cpus.push(v.pointer("/stats/cpu_percent").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                disks.push((v.pointer("/disk/used_bytes").and_then(Value::as_u64).unwrap_or(0) >> 20) as i32);
            }
        }
        if !ids.is_empty() {
            // Nur Server, die es im Panel gibt (Fremdschlüssel; ein unbekannter Server würde sonst alles abbrechen).
            let r = sqlx::query(
                "INSERT INTO server_usage (server_id, at, mem_mb, cpu, disk_mb)
                 SELECT u.id, $5, u.mem, u.cpu, u.disk FROM unnest($1::uuid[], $2::int[], $3::real[], $4::int[]) AS u(id, mem, cpu, disk)
                 WHERE EXISTS (SELECT 1 FROM servers v WHERE v.id = u.id)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&ids)
            .bind(&mems)
            .bind(&cpus)
            .bind(&disks)
            .bind(now)
            .execute(&s.db)
            .await;
            if let Err(e) = r {
                tracing::warn!("Messwerte speichern: {e}");
            }
        }
        // Alte Werte stündlich löschen (Index auf `at`).
        if last_purge.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
            last_purge = Some(std::time::Instant::now());
            let _ = sqlx::query("DELETE FROM server_usage WHERE at < now() - interval '8 days'").execute(&s.db).await;
        }
        if last_check.elapsed() > Duration::from_secs(6 * 3600) {
            last_check = std::time::Instant::now();
            for id in at_limit(&s).await {
                crate::notify::server_event(&s, id, crate::notify::Event::Resources, &[]).await;
            }
        }
    }
}

/// Server, die in den letzten 24 h (mind. 6 h Messwerte) in 90 % der Zeit über 90 % ihres RAMs lagen.
async fn at_limit(s: &AppState) -> Vec<Uuid> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT u.server_id FROM server_usage u JOIN servers v ON v.id = u.server_id
         WHERE v.tenant_id = $1 AND u.at > now() - interval '24 hours' AND v.memory_mb > 0
         GROUP BY u.server_id, v.memory_mb
         HAVING count(*) >= 72 AND percentile_cont(0.1) WITHIN GROUP (ORDER BY u.mem_mb) >= v.memory_mb * 0.9",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    rows.into_iter().map(|r| r.0).collect()
}

/// Wie `at_limit`, aber nur für einen Server (nutzt den Primärschlüssel server_id, at).
async fn at_limit_one(s: &AppState, id: Uuid, memory_mb: i64) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT count(*) >= 72 AND percentile_cont(0.1) WITHIN GROUP (ORDER BY mem_mb) >= $2 * 0.9
         FROM server_usage WHERE server_id = $1 AND at > now() - interval '24 hours'",
    )
    .bind(id)
    .bind(memory_mb as f64)
    .fetch_one(&s.db)
    .await
    .ok()
    .unwrap_or(false)
}

#[derive(Deserialize)]
struct UsageQ {
    #[serde(default)]
    range: String,
}

async fn upgrade_link(s: &AppState, id: Uuid) -> Option<String> {
    let (url, ext): (Option<String>, Option<String>) = sqlx::query_as("SELECT p.upgrade_url, v.external_id FROM servers v LEFT JOIN panel_settings p ON p.tenant_id = v.tenant_id WHERE v.id = $1")
        .bind(id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()?;
    let url = url.filter(|u| !u.is_empty())?;
    let enc = |v: &str| crate::s3::uri_encode(v, true);
    Some(url.replace("{server_id}", &id.to_string()).replace("{external_id}", &enc(ext.as_deref().unwrap_or(""))))
}

async fn usage(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<UsageQ>) -> ApiResult<Json<Value>> {
    let row = access(&s, &user, id).await?.row;
    let week = q.range == "7d";
    let rows: Vec<(DateTime<Utc>, f64, i32, f64, i32)> = sqlx::query_as(if week {
        "SELECT date_trunc('hour', at), avg(mem_mb)::float8, max(mem_mb), avg(cpu)::float8, max(disk_mb) FROM server_usage WHERE server_id = $1 AND at > now() - interval '7 days' GROUP BY 1 ORDER BY 1"
    } else {
        "SELECT at, mem_mb::float8, mem_mb, cpu::float8, disk_mb FROM server_usage WHERE server_id = $1 AND at > now() - interval '24 hours' ORDER BY at"
    })
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let upgrade = row.memory_mb > 0 && at_limit_one(&s, id, row.memory_mb).await;
    Ok(Json(json!({
        "range": if week { "7d" } else { "24h" },
        "limits": { "memory_mb": row.memory_mb, "cpu_percent": row.cpu_percent, "disk_mb": row.disk_mb },
        "points": rows.into_iter().map(|(at, mem, mem_max, cpu, disk)| json!({ "at": at, "mem": mem.round(), "mem_max": mem_max, "cpu": (cpu * 10.0).round() / 10.0, "disk": disk })).collect::<Vec<_>>(),
        "upgrade": { "recommended": upgrade, "url": if upgrade { upgrade_link(&s, id).await } else { None } },
    })))
}

async fn get_url(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let r: Option<(Option<String>,)> = sqlx::query_as("SELECT upgrade_url FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    Ok(Json(json!({ "url": r.and_then(|r| r.0) })))
}

#[derive(Deserialize)]
struct UrlReq {
    url: String,
}

async fn put_url(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<UrlReq>) -> ApiResult<StatusCode> {
    let url = r.url.trim();
    if !url.is_empty() && (!url.starts_with("https://") || url.len() > 300 || url.contains(['"', '<', '>', ' '])) {
        return Err(bad("Upgrade-Link: https://…"));
    }
    sqlx::query("INSERT INTO panel_settings (tenant_id, upgrade_url) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET upgrade_url = $2")
        .bind(s.tenant_id)
        .bind(if url.is_empty() { None } else { Some(url) })
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "settings.upgrade_url", json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}
