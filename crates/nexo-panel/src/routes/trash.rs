//! Papierkorb für gelöschte Server (wie in Plesk: versehentlich oder wegen offener Rechnung
//! gelöschte Server lassen sich zurückholen).
//!
//! Gelöschte Server werden beendet und verschwinden für Kunden, Hintergrundaufgaben und
//! Kapazitätsrechnung (Sicht `servers`, siehe Migration 0028). Dateien, Backups, Datenbanken und
//! Ports bleiben bis zum Ablauf der Frist erhalten; danach löscht der Worker alles endgültig.

use crate::{
    auth::AdminUser,
    error::{ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/trash", get(list))
        .route("/api/admin/trash/settings", get(get_settings).put(put_settings))
        .route("/api/admin/trash/{id}", delete(purge))
        .route("/api/admin/trash/{id}/restore", post(restore))
        .route("/api/admin/trash/orphans/{id}", delete(purge_orphan))
}

pub const MAX_DAYS: i32 = 90;

pub async fn days(s: &AppState) -> i32 {
    sqlx::query_as::<_, (i32,)>("SELECT trash_days FROM panel_settings WHERE tenant_id = $1")
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .map_or(14, |r| r.0)
}

/// Server löschen: in den Papierkorb, oder endgültig (`purge`, oder Frist 0).
/// Liefert die externe ID und ob der Server wiederherstellbar ist.
pub async fn delete_server(s: &AppState, id: Uuid, by: Option<Uuid>, purge: bool) -> ApiResult<(Option<String>, bool)> {
    if purge || days(s).await <= 0 {
        return Ok((crate::routes::admin::remove_server(s, id).await?, false));
    }
    // Unterserver eines aufgeteilten Servers wandern mit in den Papierkorb (und kommen mit zurück).
    let kids: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers WHERE parent_id = $1").bind(id).fetch_all(&s.db).await?;
    for (kid,) in kids {
        Box::pin(delete_server(s, kid, by, false)).await?;
    }
    let (node_id, external_id): (Uuid, Option<String>) = sqlx::query_as("SELECT node_id, external_id FROM servers WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    // Erst beenden, dann verstecken: ein laufender Server soll nicht unsichtbar weiterlaufen.
    let node = s.node(node_id).await?;
    let path = format!("/api/servers/{id}");
    match node.get::<Value>(&path).await {
        Ok(info) => {
            // Schlafmodus aus: sonst würde ein Spieler-Verbindungsversuch den Server wecken.
            node.patch(&path, &json!({ "sleep": Value::Null })).await?;
            if info.get("state").and_then(Value::as_str) != Some("offline") {
                node.post(&format!("{path}/power"), &json!({ "action": "kill" })).await?;
                for _ in 0..40 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let st: Value = node.get(&path).await?;
                    if st.get("state").and_then(Value::as_str) == Some("offline") {
                        break;
                    }
                }
            }
        }
        Err(ApiError::NotFound) => {}
        Err(e) => return Err(e),
    }
    sqlx::query("UPDATE servers_all SET deleted_at = now(), deleted_by = $2 WHERE id = $1").bind(id).bind(by).execute(&s.db).await?;
    // Freigaben/Links des Servers sollen nicht weiter funktionieren.
    sqlx::query("DELETE FROM log_shares WHERE server_id = $1").bind(id).execute(&s.db).await.ok();
    Ok((external_id, true))
}

/// Alle Server im Papierkorb, die einem Benutzer gehören, endgültig löschen (Kontolöschung).
pub async fn purge_owned(s: &AppState, owner: Uuid) -> ApiResult<()> {
    let ids: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE owner_id = $1 AND deleted_at IS NOT NULL").bind(owner).fetch_all(&s.db).await?;
    for (id,) in ids {
        crate::routes::admin::remove_server(s, id).await?;
    }
    Ok(())
}

/// id, Name, externe ID, Besitzer, Node, gelöscht am, gelöscht von, RAM, Platte, Löschen läuft
type TrashRow = (Uuid, String, Option<String>, String, String, chrono::DateTime<chrono::Utc>, Option<String>, i64, i64, bool);

async fn list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let rows: Vec<TrashRow> = sqlx::query_as(
        "SELECT s.id, s.name, s.external_id, u.username, n.name, s.deleted_at, d.username, s.memory_mb::BIGINT, s.disk_mb::BIGINT, s.purge_pending
         FROM servers_all s
         JOIN users u ON u.id = s.owner_id
         JOIN nodes n ON n.id = s.node_id
         LEFT JOIN users d ON d.id = s.deleted_by
         WHERE s.tenant_id = $1 AND s.deleted_at IS NOT NULL
         ORDER BY s.deleted_at DESC",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let days = days(&s).await;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, ext, owner, node, at, by, mem, disk, pending)| {
            json!({
                "id": id, "name": name, "external_id": ext, "owner": owner, "node": node,
                "deleted_at": at, "deleted_by": by, "purge_at": if pending { chrono::Utc::now() } else { at + chrono::Duration::days(days.max(0) as i64) },
                "memory_mb": mem, "disk_mb": disk, "purge_pending": pending,
            })
        })
        .collect();
    let orphans: Vec<(Uuid, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT o.server_id, o.name, n.name, o.first_seen FROM node_orphans o JOIN nodes n ON n.id = o.node_id WHERE n.tenant_id = $1 ORDER BY o.first_seen",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let orphans: Vec<Value> = orphans
        .into_iter()
        .map(|(id, name, node, seen)| json!({ "id": id, "name": name, "node": node, "first_seen": seen, "purge_at": seen + chrono::Duration::days(days.max(1) as i64) }))
        .collect();
    Ok(Json(json!({ "days": days, "servers": items, "orphans": orphans })))
}

async fn restore(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    // Unterserver nur zusammen mit dem Hauptserver (sonst gehörten die Ressourcen niemandem).
    let parent: Option<(Option<Uuid>, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
        "SELECT p.id, p.deleted_at FROM servers_all c JOIN servers_all p ON p.id = c.parent_id WHERE c.id = $1",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    if let Some((_, Some(_))) = parent {
        return Err(ApiError::Conflict("Das ist ein Unterserver – bitte den Hauptserver wiederherstellen, er kommt dann mit".into()));
    }
    let row: Option<(Option<String>, bool)> = sqlx::query_as(
        "UPDATE servers_all s SET deleted_at = NULL, deleted_by = NULL
         FROM users u WHERE s.id = $1 AND s.tenant_id = $2 AND s.deleted_at IS NOT NULL AND NOT s.purge_pending AND u.id = s.owner_id
         RETURNING s.external_id, u.disabled",
    )
    .bind(id)
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    let (external_id, owner_disabled) = row.ok_or(ApiError::NotFound)?;
    // Unterserver, die zusammen mit dem Hauptserver gelöscht wurden, kommen mit zurück.
    let kids: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE servers_all c SET deleted_at = NULL, deleted_by = NULL
         WHERE c.parent_id = $1 AND c.deleted_at IS NOT NULL AND NOT c.purge_pending RETURNING c.id",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    for (kid,) in kids {
        let row: crate::routes::servers::ServerRow =
            sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(kid).fetch_one(&s.db).await?;
        let _ = crate::routes::sleep::push(&s, &row, crate::routes::sleep::settings(&s).await).await;
    }
    // Schlafmodus wie vorher einstellen (der Server bleibt gestoppt).
    let fresh: crate::routes::servers::ServerRow =
        sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(id).fetch_one(&s.db).await?;
    let mut warning = None;
    if let Err(e) = crate::routes::sleep::push(&s, &fresh, crate::routes::sleep::settings(&s).await).await {
        warning = Some(format!("Node nicht erreichbar ({e}) – der Schlafmodus wird beim nächsten Speichern übernommen"));
    }
    s.audit(Some(admin.id), Some(id), "server.restore", json!({ "server": id })).await;
    crate::webhooks::emit(&s, "server.restored", json!({ "server_id": id, "external_id": external_id })).await;
    Ok(Json(json!({ "restored": true, "owner_disabled": owner_disabled, "warning": warning })))
}

async fn purge(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let found: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NOT NULL").bind(id).bind(s.tenant_id).fetch_optional(&s.db).await?;
    found.ok_or(ApiError::NotFound)?;
    crate::routes::admin::remove_server(&s, id).await?;
    s.audit(Some(admin.id), None, "server.purge", json!({ "server": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "days": days(&s).await, "max_days": MAX_DAYS })))
}

#[derive(Deserialize)]
struct SettingsReq {
    days: i32,
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    if !(0..=MAX_DAYS).contains(&r.days) {
        return Err(ApiError::BadRequest(format!("Frist muss zwischen 0 und {MAX_DAYS} Tagen liegen")));
    }
    sqlx::query("INSERT INTO panel_settings (tenant_id, trash_days) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET trash_days = $2")
        .bind(s.tenant_id)
        .bind(r.days)
        .execute(&s.db)
        .await?;
    s.audit(Some(admin.id), None, "settings.trash", json!({ "days": r.days })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Stündlich: abgelaufene Server endgültig löschen.
pub async fn worker(s: AppState) {
    // Erster Lauf kurz nach dem Start (Panel-Neustarts sollen das Aufräumen nicht verzögern).
    let mut wait = Duration::from_secs(90);
    loop {
        tokio::time::sleep(wait).await;
        wait = Duration::from_secs(3600);
        let days = days(&s).await;
        let due: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE tenant_id = $1 AND deleted_at IS NOT NULL AND (purge_pending OR deleted_at < now() - make_interval(days => $2))")
            .bind(s.tenant_id)
            .bind(days.max(0))
            .fetch_all(&s.db)
            .await
            .unwrap_or_default();
        for (id,) in due {
            match crate::routes::admin::remove_server(&s, id).await {
                Ok(_) => s.audit(None, None, "server.purge", json!({ "server": id, "reason": "expired" })).await,
                Err(e) => tracing::warn!(server = %id, "Papierkorb: endgültiges Löschen fehlgeschlagen: {e}"),
            }
        }
        if let Err(e) = orphans(&s, days).await {
            tracing::warn!("Verwaiste Server prüfen: {e:#}");
        }
    }
}

/// Server auf den Nodes, die das Panel nicht (mehr) kennt – z. B. nach dem Zurückspielen einer
/// älteren Panel-Sicherung oder wenn ein Löschen nur halb geklappt hat. Sie werden gemerkt, im
/// Papierkorb angezeigt und erst nach der Papierkorb-Frist (mindestens 1 Tag) von der Node
/// gelöscht. Während Umzügen/Übertragungen wird nichts angefasst.
async fn orphans(s: &AppState, days: i32) -> anyhow::Result<()> {
    if crate::jobs::running(s, "migrate", None).await || crate::jobs::running(s, "transfer", None).await {
        return Ok(());
    }
    let nodes: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?;
    for (node_id,) in nodes {
        let Ok(node) = s.node(node_id).await else { continue };
        // Node nicht erreichbar: nichts ändern (auch die Merkliste nicht).
        let Ok(list) = node.get::<Vec<Value>>("/api/servers").await else { continue };
        let ids: Vec<Uuid> = list.iter().filter_map(|v| v.get("id")?.as_str()?.parse().ok()).collect();
        if let Err(e) = moved_leftovers(s, node_id, &node, &ids).await {
            tracing::warn!(node = %node_id, "Reste von Umzügen prüfen: {e:#}");
        }
        // Auch Server im Papierkorb und auf anderen Nodes zählen als bekannt (Umzug, Wiederherstellen).
        let known: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE id = ANY($1)").bind(&ids).fetch_all(&s.db).await?;
        let known: std::collections::HashSet<Uuid> = known.into_iter().map(|r| r.0).collect();
        let mut unknown = Vec::new();
        for v in &list {
            let Some(id) = v.get("id").and_then(Value::as_str).and_then(|i| i.parse::<Uuid>().ok()) else { continue };
            if known.contains(&id) {
                continue;
            }
            unknown.push(id);
            let name = v.get("name").and_then(Value::as_str).unwrap_or_default();
            sqlx::query("INSERT INTO node_orphans (node_id, server_id, name) VALUES ($1, $2, $3) ON CONFLICT (node_id, server_id) DO UPDATE SET name = EXCLUDED.name")
                .bind(node_id)
                .bind(id)
                .bind(name)
                .execute(&s.db)
                .await?;
        }
        // Wieder bekannt oder schon weg: aus der Merkliste.
        sqlx::query("DELETE FROM node_orphans WHERE node_id = $1 AND NOT (server_id = ANY($2))").bind(node_id).bind(&unknown).execute(&s.db).await?;
        let due: Vec<(Uuid,)> = sqlx::query_as("SELECT server_id FROM node_orphans WHERE node_id = $1 AND first_seen < now() - make_interval(days => $2)")
            .bind(node_id)
            .bind(days.max(1))
            .fetch_all(&s.db)
            .await?;
        for (id,) in due {
            match delete_on_node(&node, id).await {
                Ok(()) => {
                    sqlx::query("DELETE FROM node_orphans WHERE node_id = $1 AND server_id = $2").bind(node_id).bind(id).execute(&s.db).await?;
                    s.audit(None, None, "server.orphan_purge", json!({ "server": id, "node": node_id })).await;
                }
                Err(e) => tracing::warn!(server = %id, "Verwaisten Server nicht gelöscht: {e}"),
            }
        }
    }
    Ok(())
}

/// Server auf der Node beenden und löschen (für verwaiste Server ohne Panel-Eintrag).
async fn delete_on_node(node: &crate::node_client::NodeClient, id: Uuid) -> ApiResult<()> {
    let path = format!("/api/servers/{id}");
    let info: Value = match node.get(&path).await {
        Ok(v) => v,
        Err(ApiError::NotFound) => return Ok(()),
        Err(e) => return Err(e),
    };
    if info.get("state").and_then(Value::as_str) != Some("offline") {
        node.post(&format!("{path}/power"), &json!({ "action": "kill" })).await?;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let st: Value = node.get(&path).await?;
            if st.get("state").and_then(Value::as_str) == Some("offline") {
                break;
            }
        }
    }
    match node.delete_long(&path).await {
        Err(ApiError::NotFound) => Ok(()),
        r => r,
    }
}

/// Reste nach einem Umzug (z. B. CPU-Klassen-Wechsel): Der Server gehört laut Panel zu einem
/// anderen Node, liegt aber noch auf diesem. Gelöscht wird nur, wenn er auf seinem richtigen
/// Node wirklich vorhanden ist – sonst könnte die Kopie hier die einzige sein.
async fn moved_leftovers(s: &AppState, node_id: Uuid, node: &crate::node_client::NodeClient, ids: &[Uuid]) -> anyhow::Result<()> {
    let elsewhere: Vec<(Uuid, Uuid, String)> = sqlx::query_as("SELECT id, node_id, name FROM servers_all WHERE id = ANY($1) AND node_id <> $2")
        .bind(ids)
        .bind(node_id)
        .fetch_all(&s.db)
        .await?;
    for (id, home, name) in elsewhere {
        let Ok(home_node) = s.node(home).await else { continue };
        if home_node.get::<Value>(&format!("/api/servers/{id}")).await.is_err() {
            tracing::warn!(server = %id, "Rest auf altem Node bleibt: Server fehlt auf seinem aktuellen Node");
            continue;
        }
        match delete_on_node(node, id).await {
            Ok(()) => {
                tracing::info!(server = %id, %name, "Rest eines Umzugs vom alten Node gelöscht");
                s.audit(None, Some(id), "server.move_leftover_purge", json!({ "server": id, "node": node_id })).await;
            }
            Err(e) => tracing::warn!(server = %id, "Rest eines Umzugs nicht gelöscht: {e}"),
        }
    }
    Ok(())
}

/// Verwaisten Server sofort von der Node löschen (Knopf im Papierkorb).
async fn purge_orphan(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT o.node_id FROM node_orphans o JOIN nodes n ON n.id = o.node_id WHERE o.server_id = $1 AND n.tenant_id = $2")
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let (node_id,) = row.ok_or(ApiError::NotFound)?;
    // Sicherheitsnetz: nie einen Server löschen, den das Panel inzwischen kennt.
    let known: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM servers_all WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
    if known.is_some() {
        sqlx::query("DELETE FROM node_orphans WHERE server_id = $1").bind(id).execute(&s.db).await?;
        return Err(ApiError::Conflict("Dieser Server ist dem Panel bekannt und wird nicht gelöscht".into()));
    }
    delete_on_node(&s.node(node_id).await?, id).await?;
    sqlx::query("DELETE FROM node_orphans WHERE node_id = $1 AND server_id = $2").bind(node_id).bind(id).execute(&s.db).await?;
    s.audit(Some(admin.id), None, "server.orphan_purge", json!({ "server": id, "node": node_id })).await;
    Ok(StatusCode::NO_CONTENT)
}
