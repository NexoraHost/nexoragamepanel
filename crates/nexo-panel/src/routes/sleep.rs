//! Schlafmodus – **entfernt** (Migration 0032): funktionierte nur bei Spielen mit abfragbarer
//! Spielerzahl. Übrig ist nur, was nötig ist, um ihn auf den Nodes überall abzuschalten:
//! `settings()` liefert immer „aus“, `node_spec()` damit immer `null`, und `cleanup()` schickt das
//! einmalig an alle Server.

use crate::{
    error::ApiResult,
    routes::servers::{ServerRow, SERVER_COLS},
    state::AppState,
};
use axum::Router;
use nexo_common::template::Template;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
}

/// Einmalig nach dem Update: Schlafmodus auf allen Nodes für alle Server abschalten (schlafende
/// Server wacht der Node dabei auf). Wird wiederholt, bis alle Nodes erreichbar waren.
pub async fn cleanup(s: AppState) {
    use futures_util::StreamExt;
    // Bereits erledigte Server werden bei einem neuen Versuch übersprungen.
    let mut done_ids: std::collections::HashSet<Uuid> = Default::default();
    loop {
        let done: Option<(bool,)> = sqlx::query_as("SELECT sleep_cleanup_done FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await.ok().flatten();
        if done.is_none_or(|d| d.0) {
            return;
        }
        let rows: Vec<ServerRow> = sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers WHERE tenant_id = $1")).bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
        let set = settings(&s).await;
        // Höchstens 16 gleichzeitig (statt allen Servern auf einmal).
        let total = rows.len();
        let pending: Vec<ServerRow> = rows.into_iter().filter(|r| !done_ids.contains(&r.id)).collect();
        let results: Vec<(Uuid, bool)> = futures_util::stream::iter(pending)
            .map(|r| {
                let s = s.clone();
                async move { (r.id, !s.node_down(r.node_id) && push(&s, &r, set).await.is_ok()) }
            })
            .buffer_unordered(16)
            .collect()
            .await;
        done_ids.extend(results.iter().filter(|r| r.1).map(|r| r.0));
        let failed = results.iter().filter(|r| !r.1).count();
        if failed == 0 {
            let _ = sqlx::query("UPDATE panel_settings SET sleep_cleanup_done = true WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await;
            tracing::info!(servers = total, "Schlafmodus auf allen Servern abgeschaltet");
            return;
        }
        tracing::warn!(failed, "Schlafmodus abschalten: {failed} Server nicht erreichbar – neuer Versuch in 10 Minuten");
        tokio::time::sleep(std::time::Duration::from_secs(600)).await;
    }
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub allowed: bool,
    pub minutes: i32,
    pub default_on: bool,
}

pub async fn settings(s: &AppState) -> Settings {
    let row: Option<(bool, i32, bool)> = sqlx::query_as("SELECT sleep_allowed, sleep_minutes, sleep_default FROM panel_settings WHERE tenant_id = $1")
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten();
    let (_, minutes, _) = row.unwrap_or((false, 15, false));
    // Funktion entfernt: immer aus.
    Settings { allowed: false, minutes, default_on: false }
}

/// Einstellung für den Node: `null` = aus, sonst Protokoll/Port/Minuten.
pub fn node_spec(set: Settings, template: Option<&Template>, enabled: Option<bool>, port: i32) -> Value {
    let Some((query, offset)) = template.and_then(|t| t.sleep_query()) else { return Value::Null };
    if !set.allowed || !enabled.unwrap_or(set.default_on) {
        return Value::Null;
    }
    let query_port = (query == "a2s").then(|| (port + offset).clamp(1, 65535));
    json!({ "protocol": query, "query_port": query_port, "minutes": set.minutes })
}

async fn template_of(s: &AppState, row: &ServerRow) -> ApiResult<Option<Template>> {
    let Some(tid) = row.template_id else { return Ok(None) };
    let d: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?;
    Ok(d.and_then(|(d,)| serde_json::from_value(d).ok()))
}

async fn primary_port(s: &AppState, server: Uuid) -> ApiResult<i32> {
    let p: Option<(i32,)> = sqlx::query_as("SELECT port FROM allocations WHERE server_id = $1 AND is_primary").bind(server).fetch_optional(&s.db).await?;
    Ok(p.map(|p| p.0).unwrap_or(0))
}

/// Aktuelle Einstellung an den Node schicken.
pub async fn push(s: &AppState, row: &ServerRow, set: Settings) -> ApiResult<()> {
    let (enabled,): (Option<bool>,) = sqlx::query_as("SELECT sleep_enabled FROM servers WHERE id = $1").bind(row.id).fetch_one(&s.db).await?;
    let t = template_of(s, row).await?;
    let spec = node_spec(set, t.as_ref(), enabled, primary_port(s, row.id).await?);
    s.node(row.node_id).await?.patch(&format!("/api/servers/{}", row.id), &json!({ "sleep": spec })).await
}

/// Angaben für die Server-Ansicht.
pub async fn info(s: &AppState, row: &ServerRow, template: Option<&Template>, sleeping: bool) -> ApiResult<Value> {
    let set = settings(s).await;
    let (enabled,): (Option<bool>,) = sqlx::query_as("SELECT sleep_enabled FROM servers WHERE id = $1").bind(row.id).fetch_one(&s.db).await?;
    let supported = set.allowed && template.and_then(|t| t.sleep_query()).is_some();
    Ok(json!({ "supported": supported, "enabled": supported && enabled.unwrap_or(set.default_on), "minutes": set.minutes, "sleeping": sleeping }))
}
