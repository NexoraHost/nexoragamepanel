//! Länger laufende Aufträge in der Datenbank (Fortschritt sichtbar, übersteht Panel-Neustarts).

use crate::state::AppState;
use serde_json::{json, Value};
use uuid::Uuid;

pub async fn create(s: &AppState, kind: &str, server: Option<Uuid>, step: &str, data: Value) -> anyhow::Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO jobs (id, tenant_id, kind, server_id, step, data) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(id)
        .bind(s.tenant_id)
        .bind(kind)
        .bind(server)
        .bind(step)
        .bind(data)
        .execute(&s.db)
        .await?;
    Ok(id)
}

/// Läuft schon ein Auftrag dieser Art (für diesen Server bzw. überhaupt)?
pub async fn running(s: &AppState, kind: &str, server: Option<Uuid>) -> bool {
    let r: Option<(bool,)> = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE tenant_id = $1 AND kind = $2 AND state = 'running' AND ($3::uuid IS NULL OR server_id = $3))",
    )
    .bind(s.tenant_id)
    .bind(kind)
    .bind(server)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    r.is_some_and(|r| r.0)
}

pub async fn step(s: &AppState, id: Uuid, text: &str) {
    let _ = sqlx::query("UPDATE jobs SET step = $2, updated_at = now() WHERE id = $1").bind(id).bind(text).execute(&s.db).await;
}

/// Teile der Daten setzen (werden zusammengeführt).
pub async fn merge(s: &AppState, id: Uuid, patch: Value) {
    let _ = sqlx::query("UPDATE jobs SET data = data || $2, updated_at = now() WHERE id = $1").bind(id).bind(patch).execute(&s.db).await;
}

pub async fn finish(s: &AppState, id: Uuid, result: Result<&str, String>) {
    let (state, step, error) = match result {
        Ok(step) => ("ok", step.to_string(), None),
        Err(e) => ("failed", String::new(), Some(e)),
    };
    let _ = sqlx::query("UPDATE jobs SET state = $2, step = CASE WHEN $3 = '' THEN step ELSE $3 END, error = $4, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(state)
        .bind(step)
        .bind(error)
        .execute(&s.db)
        .await;
}

/// Letzter Auftrag dieser Art (für die Fortschrittsanzeige).
pub async fn latest(s: &AppState, kind: &str, server: Option<Uuid>) -> Option<Value> {
    let r: Option<(String, String, Option<String>, Value)> = sqlx::query_as(
        "SELECT state, step, error, data FROM jobs WHERE tenant_id = $1 AND kind = $2 AND ($3::uuid IS NULL OR server_id = $3) ORDER BY created_at DESC LIMIT 1",
    )
    .bind(s.tenant_id)
    .bind(kind)
    .bind(server)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    r.map(|(state, step, error, data)| json!({ "state": state, "step": step, "error": error, "data": data }))
}

/// Beim Start: Aufträge, die beim letzten Beenden noch liefen, aufräumen bzw. abschließen.
pub async fn recover(s: AppState) {
    let rows: Vec<(Uuid, String, Option<Uuid>, Value)> =
        sqlx::query_as("SELECT id, kind, server_id, data FROM jobs WHERE tenant_id = $1 AND state = 'running'").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
    for (id, kind, server, data) in rows {
        let res = match kind.as_str() {
            "transfer" => crate::routes::transfer::recover(&s, id, server, &data).await,
            "migrate" => Err("Panel wurde neu gestartet – bitte erneut starten (bereits Übernommenes wird übersprungen)".to_string()),
            "modpack" => Err("Panel wurde neu gestartet – bitte das Modpack erneut installieren".to_string()),
            _ => Err("abgebrochen".to_string()),
        };
        match res {
            Ok(msg) => finish(&s, id, Ok(&msg)).await,
            Err(e) => finish(&s, id, Err(e)).await,
        }
        tracing::info!(job = %id, kind, "unterbrochenen Auftrag abgeschlossen");
    }
    // Alte Aufträge nicht ewig aufheben.
    let _ = sqlx::query("DELETE FROM jobs WHERE updated_at < now() - interval '30 days' AND state <> 'running'").execute(&s.db).await;
}
