//! Backups: anlegen, Liste (Status vom Node), sperren, löschen, herunterladen, wiederherstellen
//! (komplett oder nur einzelne Ordner). Automatische Backups (Zeitplan, vor Versionswechsel)
//! ersetzen bei vollem Limit das älteste ungesperrte.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    routes::servers::{load_perm, ServerRow},
    state::AppState,
};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/backups", get(list).post(create))
        .route("/api/servers/{id}/backups/{bid}", axum::routing::patch(update).delete(remove))
        .route("/api/servers/{id}/backups/{bid}/contents", get(contents))
        .route("/api/servers/{id}/backups/{bid}/restore", post(restore))
        .route("/api/servers/{id}/backups/{bid}/download", get(download))
}

type BackupRow = (Uuid, String, String, i64, Option<String>, bool, bool, Vec<String>, DateTime<Utc>, Option<DateTime<Utc>>, Value);

fn not_suspended(row: &ServerRow) -> ApiResult<()> {
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    Ok(())
}

/// Übernimmt den Stand laufender Backups vom Node und treibt das Hochladen in den externen Speicher voran.
pub async fn sync(s: &AppState, row: &ServerRow) -> ApiResult<()> {
    let (open,): (i64,) = sqlx::query_as("SELECT count(*) FROM backups WHERE server_id = $1 AND (state = 'running' OR remote_state IN ('pending', 'uploading'))")
        .bind(row.id)
        .fetch_one(&s.db)
        .await?;
    if open == 0 {
        return Ok(());
    }
    let storage = crate::routes::storage::storage(s).await;
    let infos: Vec<Value> = s.node_quick(row.node_id, &format!("/api/servers/{}/backups", row.id)).await?;
    for i in &infos {
        let (Some(bid), Some(state)) = (i.get("id").and_then(Value::as_str).and_then(|v| v.parse::<Uuid>().ok()), i.get("state").and_then(Value::as_str)) else { continue };
        if state == "running" {
            continue;
        }
        let r = sqlx::query(
            "UPDATE backups SET state = $3, size_bytes = $4, error = $5, finished_at = now(), remote_state = CASE WHEN $3 = 'ok' AND $6 THEN 'pending' ELSE remote_state END,
                    format = CASE WHEN $7 = 'zstd' THEN 'zstd' ELSE 'gzip' END
             WHERE id = $1 AND server_id = $2 AND state = 'running'",
        )
        .bind(bid)
        .bind(row.id)
        .bind(state)
        .bind(i.get("size_bytes").and_then(Value::as_i64).unwrap_or(0))
        .bind(i.get("error").and_then(Value::as_str))
        .bind(storage.is_some())
        .bind(i.get("format").and_then(Value::as_str).unwrap_or("gzip"))
        .execute(&s.db)
        .await?;
        if r.rows_affected() == 1 {
            if state == "ok" {
                enforce_size(s, row, bid).await?;
            }
            notify_backup(s, row.id, bid).await;
        }
        // Hochladen abgeschlossen oder fehlgeschlagen?
        if let Some(up) = i.get("upload") {
            let ustate = up.get("state").and_then(Value::as_str).unwrap_or("running");
            if ustate != "running" {
                finish_upload(s, row, storage.as_ref(), bid, ustate, up).await?;
            }
        }
    }
    // Auf dem Node unbekannt (z. B. Node neu aufgesetzt) → fehlgeschlagen.
    let known: Vec<Uuid> = infos.iter().filter_map(|i| i.get("id").and_then(Value::as_str).and_then(|v| v.parse().ok())).collect();
    sqlx::query("UPDATE backups SET state = 'failed', error = 'auf dem Node nicht gefunden', finished_at = now() WHERE server_id = $1 AND state = 'running' AND created_at < now() - interval '2 minutes' AND NOT (id = ANY($2))")
        .bind(row.id)
        .bind(&known)
        .execute(&s.db)
        .await?;
    // Fertige Backups hochladen.
    if let Some(st) = &storage {
        let pending: Vec<(Uuid, i64)> = sqlx::query_as("SELECT id, size_bytes FROM backups WHERE server_id = $1 AND state = 'ok' AND remote_state = 'pending' AND local ORDER BY created_at")
            .bind(row.id)
            .fetch_all(&s.db)
            .await?;
        for (bid, size) in pending {
            if let Err(e) = start_upload(s, row, st, bid, size).await {
                tracing::warn!(server = %row.id, backup = %bid, "Hochladen starten: {e}");
                sqlx::query("UPDATE backups SET remote_state = 'failed', remote_error = $2 WHERE id = $1").bind(bid).bind(e.to_string()).execute(&s.db).await?;
            }
        }
    } else {
        // Speicher wurde abgeschaltet: wartende Uploads entfallen.
        sqlx::query("UPDATE backups SET remote_state = 'none' WHERE server_id = $1 AND remote_state = 'pending'").bind(row.id).execute(&s.db).await?;
    }
    Ok(())
}

/// Benachrichtigung nach einem Backup (fertig oder fehlgeschlagen).
async fn notify_backup(s: &AppState, server: Uuid, bid: Uuid) {
    let r: Option<(String, String, i64, Option<String>)> =
        sqlx::query_as("SELECT name, state, size_bytes, error FROM backups WHERE id = $1").bind(bid).fetch_optional(&s.db).await.ok().flatten();
    let Some((name, state, size, error)) = r else { return };
    crate::webhooks::emit_server(s, if state == "ok" { "backup.completed" } else { "backup.failed" }, server, json!({ "backup_id": bid, "name": name, "size_bytes": size, "error": error })).await;
    if state == "ok" {
        let size = crate::notify::fmt_bytes(size.max(0) as u64);
        crate::notify::server_event(s, server, crate::notify::Event::BackupOk, &[("name", name.as_str()), ("size", size.as_str())]).await;
    } else if state == "failed" {
        crate::notify::server_event(s, server, crate::notify::Event::BackupFailed, &[("name", name.as_str()), ("error", error.as_deref().unwrap_or("?"))]).await;
    }
}

/// Multipart-Upload anlegen und dem Node signierte Links für alle Teile geben.
async fn start_upload(s: &AppState, row: &ServerRow, st: &crate::routes::storage::Storage, bid: Uuid, size: i64) -> ApiResult<()> {
    let key = st.key(row.id, bid);
    let upload_id = st.s3.create_multipart(&key).await.map_err(|e| ApiError::Node(format!("{e:#}")))?;
    // Hochgeladen wird die verschlüsselte Fassung (etwas größer als das Archiv).
    let size = nexo_common::backupcrypt::sealed_len(size.max(0) as u64).max(1);
    // Höchstens 10 000 Teile (S3-Grenze), mindestens 64 MB pro Teil.
    let part = (64u64 << 20).max(size.div_ceil(9_000));
    let n = size.div_ceil(part).max(1);
    let now = Utc::now();
    let urls: Vec<String> = (1..=n)
        .map(|i| st.s3.presign("PUT", &key, &[("partNumber", i.to_string()), ("uploadId", upload_id.clone())], 24 * 3600, now))
        .collect::<anyhow::Result<_>>()?;
    sqlx::query("UPDATE backups SET remote_state = 'uploading', remote_key = $2, upload_id = $3, remote_error = NULL WHERE id = $1").bind(bid).bind(&key).bind(&upload_id).execute(&s.db).await?;
    let secret = hex::encode(backup_key(s, bid));
    match s.node(row.node_id).await?.post(&format!("/api/servers/{}/backups/{bid}/upload", row.id), &json!({ "part_size": part, "parts": urls, "key": secret })).await {
        Ok(r) => {
            // Ältere Nodes kennen keine Verschlüsselung und laden das Archiv unverändert hoch.
            let encrypted = r.get("encrypted").and_then(Value::as_bool).unwrap_or(false);
            sqlx::query("UPDATE backups SET remote_encrypted = $2 WHERE id = $1").bind(bid).bind(encrypted).execute(&s.db).await?;
            if !encrypted {
                tracing::warn!(server = %row.id, "Node unterstützt keine Backup-Verschlüsselung – bitte Node aktualisieren");
            }
            Ok(())
        }
        Err(e) => {
            let _ = st.s3.abort_multipart(&key, &upload_id).await;
            Err(e)
        }
    }
}

async fn finish_upload(s: &AppState, row: &ServerRow, st: Option<&crate::routes::storage::Storage>, bid: Uuid, ustate: &str, up: &Value) -> ApiResult<()> {
    let r: Option<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT remote_state, remote_key, upload_id FROM backups WHERE id = $1 AND server_id = $2").bind(bid).bind(row.id).fetch_optional(&s.db).await?;
    let Some((remote_state, Some(key), Some(upload_id))) = r else { return Ok(()) };
    if remote_state != "uploading" {
        return Ok(());
    }
    let Some(st) = st else {
        sqlx::query("UPDATE backups SET remote_state = 'failed', remote_error = 'Speicher wurde abgeschaltet' WHERE id = $1").bind(bid).execute(&s.db).await?;
        return Ok(());
    };
    let result: anyhow::Result<()> = if ustate == "ok" {
        let etags: Vec<String> = up.get("etags").and_then(Value::as_array).map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect()).unwrap_or_default();
        st.s3.complete_multipart(&key, &upload_id, &etags).await
    } else {
        let _ = st.s3.abort_multipart(&key, &upload_id).await;
        Err(anyhow::anyhow!("{}", up.get("error").and_then(Value::as_str).unwrap_or("Hochladen fehlgeschlagen")))
    };
    match result {
        Ok(()) => {
            sqlx::query("UPDATE backups SET remote_state = 'ok', upload_id = NULL, remote_error = NULL WHERE id = $1").bind(bid).execute(&s.db).await?;
            if !st.keep_local && s.node(row.node_id).await?.post(&format!("/api/servers/{}/backups/{bid}/drop-local", row.id), &json!({})).await.is_ok() {
                sqlx::query("UPDATE backups SET local = false WHERE id = $1").bind(bid).execute(&s.db).await?;
            }
        }
        Err(e) => {
            sqlx::query("UPDATE backups SET remote_state = 'failed', upload_id = NULL, remote_error = $2 WHERE id = $1").bind(bid).bind(format!("{e:#}")).execute(&s.db).await?;
            let (name,): (String,) = sqlx::query_as("SELECT name FROM backups WHERE id = $1").bind(bid).fetch_one(&s.db).await?;
            let err = format!("externer Speicher: {e:#}");
            crate::notify::server_event(s, row.id, crate::notify::Event::BackupFailed, &[("name", name.as_str()), ("error", err.as_str())]).await;
        }
    }
    Ok(())
}

/// Hintergrund: laufende Backups und Uploads auch dann abschließen, wenn niemand die Seite offen hat.
pub async fn worker(s: AppState) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        let rows: Vec<ServerRow> = sqlx::query_as(&format!(
            "SELECT {} FROM servers WHERE tenant_id = $1 AND id IN (SELECT server_id FROM backups WHERE state = 'running' OR remote_state IN ('pending', 'uploading'))",
            crate::routes::servers::SERVER_COLS
        ))
        .bind(s.tenant_id)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        // Mehrere Server gleichzeitig abgleichen: ein langsamer Node hält die anderen nicht auf.
        use futures_util::StreamExt;
        futures_util::stream::iter(rows)
            .for_each_concurrent(8, |row| {
                let s = &s;
                async move {
                    if let Err(e) = sync(s, &row).await {
                        tracing::debug!(server = %row.id, "Backups abgleichen: {e}");
                    }
                }
            })
            .await;
    }
}

/// Schlüssel eines Backups im externen Speicher: aus dem App-Schlüssel abgeleitet, eigener
/// Schlüssel je Backup. Ohne `PANEL_APP_KEY` sind die Backups dort nicht lesbar.
fn backup_key(s: &AppState, bid: Uuid) -> nexo_common::backupcrypt::Key {
    s.secrets.derive_key(format!("nexoforge-backup-v1:{bid}").as_bytes())
}

struct Remote {
    url: String,
    /// Gesetzt, wenn das Archiv dort verschlüsselt liegt.
    key: Option<nexo_common::backupcrypt::Key>,
}

/// Signierter Download-Link aus dem externen Speicher (für Backups, die nur dort liegen).
async fn remote_url(s: &AppState, row: &ServerRow, bid: Uuid, filename: Option<&str>) -> ApiResult<Option<Remote>> {
    let r: (bool, String, Option<String>, bool) =
        sqlx::query_as("SELECT local, remote_state, remote_key, remote_encrypted FROM backups WHERE id = $1 AND server_id = $2").bind(bid).bind(row.id).fetch_one(&s.db).await?;
    let (local, remote_state, key, encrypted) = r;
    if local {
        return Ok(None);
    }
    let (Some(key), "ok") = (key, remote_state.as_str()) else { return Err(bad("Backup liegt weder auf dem Node noch im Speicher")) };
    let st = crate::routes::storage::storage(s).await.ok_or_else(|| bad("Externer Speicher ist nicht mehr eingerichtet"))?;
    let extra: Vec<(&str, String)> = filename.map(|f| vec![("response-content-disposition", format!("attachment; filename=\"{f}\""))]).unwrap_or_default();
    let url = st.s3.presign("GET", &key, &extra, 6 * 3600, Utc::now())?;
    Ok(Some(Remote { url, key: encrypted.then(|| backup_key(s, bid)) }))
}

async fn decrypted_download(url: &str, key: nexo_common::backupcrypt::Key, file: &str) -> ApiResult<Response> {
    use futures_util::StreamExt;
    let resp = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(anyhow::Error::from)?
        .get(url)
        .send()
        .await
        .map_err(|e| ApiError::Node(format!("Externer Speicher: {e}")))?;
    if !resp.status().is_success() {
        return Err(ApiError::Node(format!("Externer Speicher antwortet {}", resp.status())));
    }
    // Ein Fehler mitten im Strom bricht den Download ab: der Browser meldet ihn als fehlgeschlagen,
    // statt eine beschädigte Datei als fertig zu speichern.
    let stream = futures_util::stream::unfold((resp.bytes_stream(), Some(nexo_common::backupcrypt::Opener::new(key))), |(mut src, opener)| async move {
        let mut o = opener?;
        match src.next().await {
            Some(Ok(chunk)) => match o.push(&chunk) {
                Ok(plain) => Some((Ok(axum::body::Bytes::from(plain)), (src, Some(o)))),
                Err(e) => Some((Err(std::io::Error::other(e.to_string())), (src, None))),
            },
            Some(Err(e)) => Some((Err(std::io::Error::other(e.to_string())), (src, None))),
            None => match o.finish() {
                Ok(plain) => Some((Ok(axum::body::Bytes::from(plain)), (src, None))),
                Err(e) => Some((Err(std::io::Error::other(e.to_string())), (src, None))),
            },
        }
    });
    Ok((
        [(header::CONTENT_TYPE, (if file.ends_with(".zst") { "application/zstd" } else { "application/gzip" }).to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\""))],
        // fuse: nach dem Ende darf der Strom gefahrlos erneut abgefragt werden.
        Body::from_stream(stream.fuse()),
    )
        .into_response())
}

/// Laufende oder gerade beendete Datenbank-Wiederherstellung (für die Anzeige; ältere Ergebnisse nicht).
async fn db_restore_status(s: &AppState, server: Uuid) -> Option<Value> {
    let r: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT state, step, error FROM jobs WHERE tenant_id = $1 AND kind = 'dbrestore' AND server_id = $2
           AND (state = 'running' OR updated_at > now() - interval '15 minutes') ORDER BY created_at DESC LIMIT 1",
    )
    .bind(s.tenant_id)
    .bind(server)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    r.map(|(state, step, error)| json!({ "state": state, "step": step, "error": error }))
}

/// Belegter Backup-Speicher. Ein aufgeteilter Server teilt sich das Kontingent des Pakets mit
/// seinen Unterservern – gezählt wird die ganze Familie (sonst hätte jeder Teil das volle Kontingent).
async fn used_bytes(s: &AppState, server: Uuid) -> ApiResult<i64> {
    let family: Vec<(Uuid,)> = sqlx::query_as(
        "WITH r AS (SELECT COALESCE(parent_id, id) AS root FROM servers_all WHERE id = $1)
         SELECT id FROM servers_all, r WHERE id = r.root OR parent_id = r.root",
    )
    .bind(server)
    .fetch_all(&s.db)
    .await?;
    let ids: Vec<Uuid> = if family.is_empty() { vec![server] } else { family.into_iter().map(|(i,)| i).collect() };
    let (total,): (i64,) = sqlx::query_as("SELECT COALESCE(sum(size_bytes), 0)::BIGINT FROM backups WHERE server_id = ANY($1) AND state = 'ok'").bind(&ids).fetch_one(&s.db).await?;
    let mut dumps = 0;
    for id in &ids {
        dumps += crate::routes::dbdump::used_bytes(s, *id).await;
    }
    Ok(total + dumps)
}

/// Backup-Speicher (GB-Grenze des Pakets) einhalten: Ein automatisches Backup verdrängt ältere,
/// ungesperrte; passt es trotzdem nicht – oder ist es ein manuelles –, wird es verworfen.
async fn enforce_size(s: &AppState, row: &ServerRow, bid: Uuid) -> ApiResult<()> {
    if row.backup_size_mb <= 0 {
        return Ok(());
    }
    let limit = row.backup_size_mb * 1024 * 1024;
    loop {
        let total = used_bytes(s, row.id).await?;
        if total <= limit {
            return Ok(());
        }
        let (automatic, size): (bool, i64) = sqlx::query_as("SELECT automatic, size_bytes FROM backups WHERE id = $1").bind(bid).fetch_one(&s.db).await?;
        let victim: Option<(Uuid,)> = if automatic && size <= limit {
            sqlx::query_as("SELECT id FROM backups WHERE server_id = $1 AND state = 'ok' AND NOT locked AND id <> $2 ORDER BY automatic DESC, created_at LIMIT 1")
                .bind(row.id)
                .bind(bid)
                .fetch_optional(&s.db)
                .await?
        } else {
            None
        };
        match victim {
            Some((old,)) => delete_backup(s, row, old).await?,
            None => {
                let _ = s.node(row.node_id).await?.delete(&format!("/api/servers/{}/backups/{bid}", row.id)).await;
                let msg = format!(
                    "Backup-Speicher voll ({:.1} GB von {:.1} GB, dieses Backup {:.1} GB) – bitte alte Backups löschen",
                    (total - size) as f64 / 1073741824.0,
                    limit as f64 / 1073741824.0,
                    size as f64 / 1073741824.0
                );
                sqlx::query("UPDATE backups SET state = 'failed', size_bytes = 0, error = $2 WHERE id = $1").bind(bid).bind(msg).execute(&s.db).await?;
                return Ok(());
            }
        }
    }
}

/// Legt einen Backup-Eintrag an (prüft das Limit). Automatische Backups ersetzen bei vollem Limit
/// das älteste ungesperrte (zuerst automatische). Der Node-Auftrag folgt durch den Aufrufer.
pub async fn reserve(s: &AppState, row: &ServerRow, name: &str, automatic: bool, user: Option<Uuid>, ignore: &[String]) -> ApiResult<Uuid> {
    if row.backup_limit <= 0 {
        return Err(ApiError::Denied("Dein Paket enthält keine Backups".into()));
    }
    sync(s, row).await.ok();
    let (running,): (i64,) = sqlx::query_as("SELECT count(*) FROM backups WHERE server_id = $1 AND state = 'running'").bind(row.id).fetch_one(&s.db).await?;
    if running > 0 {
        return Err(ApiError::Conflict("Es läuft bereits ein Backup – bitte kurz warten".into()));
    }
    // Fehlgeschlagene zählen nicht und werden aufgeräumt.
    let stale: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM backups WHERE server_id = $1 AND state = 'failed' AND created_at < now() - interval '7 days'").bind(row.id).fetch_all(&s.db).await?;
    for (old,) in stale {
        crate::routes::dbdump::delete_for_backup(s, row.id, old).await.ok();
        sqlx::query("DELETE FROM backups WHERE id = $1").bind(old).execute(&s.db).await?;
    }
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM backups WHERE server_id = $1 AND state <> 'failed'").bind(row.id).fetch_one(&s.db).await?;
    if !automatic && row.backup_size_mb > 0 && used_bytes(s, row.id).await? >= row.backup_size_mb * 1024 * 1024 {
        return Err(ApiError::Conflict(format!("Backup-Speicher voll ({} GB) – bitte zuerst ein altes Backup löschen", row.backup_size_mb / 1024)));
    }
    if count >= row.backup_limit as i64 {
        if !automatic {
            return Err(ApiError::Conflict(format!("Backup-Limit erreicht ({}) – bitte zuerst ein altes Backup löschen", row.backup_limit)));
        }
        let oldest: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM backups WHERE server_id = $1 AND state <> 'failed' AND NOT locked ORDER BY automatic DESC, created_at LIMIT 1")
            .bind(row.id)
            .fetch_optional(&s.db)
            .await?;
        let Some((old,)) = oldest else {
            return Err(ApiError::Conflict("Backup-Limit erreicht und alle Backups sind gesperrt".into()));
        };
        delete_backup(s, row, old).await?;
    }
    let bid = Uuid::now_v7();
    sqlx::query("INSERT INTO backups (id, server_id, name, automatic, ignore, created_by) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(bid)
        .bind(row.id)
        .bind(name)
        .bind(automatic)
        .bind(ignore)
        .bind(user)
        .execute(&s.db)
        .await?;
    // Datenbanken des Servers mitsichern (läuft parallel zum Datei-Backup auf dem Node).
    crate::routes::dbdump::spawn_backup(s, row.id, bid);
    Ok(bid)
}

/// Backup sofort im Hintergrund starten (manuell oder per Zeitplan).
pub async fn start(s: &AppState, row: &ServerRow, name: &str, automatic: bool, user: Option<Uuid>, ignore: &[String]) -> ApiResult<Uuid> {
    let bid = reserve(s, row, name, automatic, user, ignore).await?;
    if let Err(e) = s.node(row.node_id).await?.post(&format!("/api/servers/{}/backups", row.id), &json!({ "id": bid, "ignore": ignore })).await {
        sqlx::query("UPDATE backups SET state = 'failed', error = $2, finished_at = now() WHERE id = $1").bind(bid).bind(e.to_string()).execute(&s.db).await?;
        return Err(e);
    }
    Ok(bid)
}

async fn delete_backup(s: &AppState, row: &ServerRow, bid: Uuid) -> ApiResult<()> {
    match s.node(row.node_id).await?.delete(&format!("/api/servers/{}/backups/{bid}", row.id)).await {
        Ok(()) | Err(ApiError::NotFound) => {}
        Err(e) => return Err(e),
    }
    let remote: Option<(Option<String>, Option<String>)> = sqlx::query_as("SELECT remote_key, upload_id FROM backups WHERE id = $1").bind(bid).fetch_optional(&s.db).await?;
    if let Some((Some(key), upload_id)) = remote {
        if let Some(st) = crate::routes::storage::storage(s).await {
            if let Some(u) = upload_id {
                let _ = st.s3.abort_multipart(&key, &u).await;
            }
            st.s3.delete(&key).await.map_err(|e| ApiError::Node(format!("Im externen Speicher nicht gelöscht: {e:#}")))?;
        }
    }
    crate::routes::dbdump::delete_for_backup(s, row.id, bid).await.map_err(|e| ApiError::Node(format!("{e:#}")))?;
    sqlx::query("DELETE FROM backups WHERE id = $1 AND server_id = $2").bind(bid).bind(row.id).execute(&s.db).await?;
    Ok(())
}

async fn list(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "backups").await?;
    if let Err(e) = sync(&s, &row).await {
        tracing::warn!(server = %id, "Backups abgleichen: {e}");
    }
    let rows: Vec<BackupRow> = sqlx::query_as(
        "SELECT id, name, state, size_bytes, error, automatic, locked, ignore, created_at, finished_at,
                json_build_object('state', remote_state, 'error', remote_error, 'local', local)
         FROM backups WHERE server_id = $1 ORDER BY created_at DESC",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let mut backups = Vec::with_capacity(rows.len());
    for (bid, name, state, size, error, automatic, locked, ignore, created_at, finished_at, remote) in rows {
        backups.push(json!({
            "id": bid, "name": name, "state": state, "size_bytes": size, "error": error, "automatic": automatic,
            "locked": locked, "ignore": ignore, "created_at": created_at, "finished_at": finished_at, "remote": remote,
            "databases": crate::routes::dbdump::list_for(&s, bid).await,
        }));
    }
    Ok(Json(json!({
        "limit": row.backup_limit,
        "size_limit_mb": row.backup_size_mb,
        "used_bytes": used_bytes(&s, id).await?,
        "external": crate::routes::storage::storage(&s).await.is_some(),
        "backups": backups,
        "db_restore": db_restore_status(&s, id).await,
    })))
}

#[derive(Deserialize)]
struct CreateReq {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ignore: Vec<String>,
}

async fn create(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<CreateReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "backups").await?;
    not_suspended(&row)?;
    let name = req.name.trim().chars().take(100).collect::<String>();
    let name = if name.is_empty() { format!("Backup vom {}", Utc::now().format("%d.%m.%Y %H:%M")) } else { name };
    let ignore: Vec<String> = req.ignore.iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    if ignore.len() > 50 || ignore.iter().any(|p| p.len() > 200 || p.starts_with('-') || p.starts_with('/') || p.split('/').any(|c| c == "..") || p.chars().any(char::is_control)) {
        return Err(bad("Ausnahmen: höchstens 50 Pfade im Serverordner, ohne „..“"));
    }
    let bid = start(&s, &row, &name, false, Some(user.id), &ignore).await?;
    s.audit(Some(user.id), Some(id), "backup.create", json!({ "backup": bid })).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": bid }))))
}

#[derive(Deserialize)]
struct UpdateReq {
    name: Option<String>,
    locked: Option<bool>,
}

async fn update(user: CurrentUser, State(s): State<AppState>, Path((id, bid)): Path<(Uuid, Uuid)>, Json(req): Json<UpdateReq>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "backups").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let name = req.name.map(|n| n.trim().chars().take(100).collect::<String>()).filter(|n| !n.is_empty());
    let r = sqlx::query("UPDATE backups SET name = COALESCE($3, name), locked = COALESCE($4, locked) WHERE id = $1 AND server_id = $2")
        .bind(bid)
        .bind(id)
        .bind(name)
        .bind(req.locked)
        .execute(&s.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn backup_state(s: &AppState, id: Uuid, bid: Uuid) -> ApiResult<(String, bool, String, DateTime<Utc>)> {
    let r: Option<(String, bool, String, DateTime<Utc>)> =
        sqlx::query_as("SELECT state, locked, name, created_at FROM backups WHERE id = $1 AND server_id = $2").bind(bid).bind(id).fetch_optional(&s.db).await?;
    r.ok_or(ApiError::NotFound)
}

async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, bid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "backups").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (state, locked, _, _) = backup_state(&s, id, bid).await?;
    if locked {
        return Err(ApiError::Conflict("Backup ist gesperrt – erst entsperren".into()));
    }
    if state == "running" {
        sync(&s, &row).await.ok();
        if backup_state(&s, id, bid).await?.0 == "running" {
            return Err(ApiError::Conflict("Backup läuft noch".into()));
        }
    }
    delete_backup(&s, &row, bid).await?;
    s.audit(Some(user.id), Some(id), "backup.delete", json!({ "backup": bid })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn contents(user: CurrentUser, State(s): State<AppState>, Path((id, bid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "backups").await?;
    backup_state(&s, id, bid).await?;
    let node = s.node(row.node_id).await?;
    match remote_url(&s, &row, bid, None).await? {
        // Schlüssel im Body, damit er in keiner URL bzw. keinem Log landet.
        Some(Remote { url, key: Some(k) }) => Ok(Json(node.post(&format!("/api/servers/{id}/backups/{bid}/contents"), &json!({ "url": url, "key": hex::encode(k) })).await?)),
        Some(Remote { url, key: None }) => Ok(Json(node.get(&format!("/api/servers/{id}/backups/{bid}/contents?url={}", crate::s3::uri_encode(&url, true))).await?)),
        None => Ok(Json(node.get(&format!("/api/servers/{id}/backups/{bid}/contents")).await?)),
    }
}

#[derive(Deserialize)]
struct RestoreReq {
    #[serde(default)]
    paths: Vec<String>,
    /// Dateien wiederherstellen (Standard: ja)
    #[serde(default)]
    files: Option<bool>,
    /// Datenbanken wiederherstellen (Standard: bei vollständiger Wiederherstellung ja)
    #[serde(default)]
    databases: Option<bool>,
}

async fn restore(user: CurrentUser, State(s): State<AppState>, Path((id, bid)): Path<(Uuid, Uuid)>, Json(req): Json<RestoreReq>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "backups").await?;
    not_suspended(&row)?;
    let (state, ..) = backup_state(&s, id, bid).await?;
    if state != "ok" {
        return Err(bad("Nur fertige Backups lassen sich wiederherstellen"));
    }
    let files = req.files.unwrap_or(true);
    let with_db = req.databases.unwrap_or(req.paths.is_empty() && files) && crate::routes::dbdump::count_ok(&s, bid).await > 0;
    if req.databases == Some(true) && !with_db {
        return Err(bad("Dieses Backup enthält keine Datenbank-Sicherung"));
    }
    if !files && !with_db {
        return Err(bad("Nichts zum Wiederherstellen ausgewählt"));
    }
    if with_db && crate::routes::dbdump::busy(&s, id).await {
        return Err(ApiError::Conflict("Datenbanken werden gerade gesichert oder wiederhergestellt – bitte kurz warten".into()));
    }
    let node = s.node(row.node_id).await?;
    if files {
        let remote = remote_url(&s, &row, bid, None).await?;
        let (url, key) = match remote {
            Some(r) => (Some(r.url), r.key.map(hex::encode)),
            None => (None, None),
        };
        node.post(&format!("/api/servers/{id}/backups/{bid}/restore"), &json!({ "paths": req.paths, "url": url, "key": key })).await?;
    } else {
        let st: Value = node.get(&format!("/api/servers/{id}")).await?;
        if st.get("state").and_then(Value::as_str) != Some("offline") {
            return Err(ApiError::Conflict("Bitte den Server zuerst stoppen".into()));
        }
    }
    if with_db {
        crate::routes::dbdump::spawn_restore(&s, id, bid).await?;
    }
    s.audit(Some(user.id), Some(id), "backup.restore", json!({ "backup": bid, "paths": req.paths, "files": files, "databases": with_db })).await;
    Ok(StatusCode::ACCEPTED)
}

async fn download(user: CurrentUser, State(s): State<AppState>, Path((id, bid)): Path<(Uuid, Uuid)>) -> ApiResult<Response> {
    let row = load_perm(&s, &user, id, "backups").await?;
    let (state, _, name, created_at) = backup_state(&s, id, bid).await?;
    if state != "ok" {
        return Err(bad("Backup ist nicht fertig"));
    }
    let safe: String = format!("{}-{}", row.name, name).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(80).collect();
    let (format,): (String,) = sqlx::query_as("SELECT format FROM backups WHERE id = $1").bind(bid).fetch_one(&s.db).await?;
    let (ext, mime) = if format == "zstd" { ("tar.zst", "application/zstd") } else { ("tar.gz", "application/gzip") };
    let file = format!("{safe}-{}.{ext}", created_at.format("%Y%m%d-%H%M"));
    s.audit(Some(user.id), Some(id), "backup.download", json!({ "backup": bid })).await;
    match remote_url(&s, &row, bid, Some(&file)).await? {
        // Unverschlüsselt (ältere Uploads): direkt von dort laden (zeitlich begrenzter Link).
        Some(Remote { url, key: None }) => return Ok((StatusCode::FOUND, [(header::LOCATION, url)]).into_response()),
        // Verschlüsselt: das Panel lädt, entschlüsselt und prüft beim Durchreichen.
        Some(Remote { url, key: Some(k) }) => return decrypted_download(&url, k, &file).await,
        None => {}
    }
    let resp = s.node(row.node_id).await?.get_stream(&format!("/api/servers/{id}/backups/{bid}/download")).await?;
    let len = resp.content_length();
    let mut r = (
        [(header::CONTENT_TYPE, mime.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\""))],
        Body::from_stream(resp.bytes_stream()),
    )
        .into_response();
    if let Some(len) = len {
        r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
    }
    Ok(r)
}

/// Räumt Umzugs-Archive auf den Nodes auf, die liegen geblieben sind (abgebrochene Umzüge, Node
/// war beim Löschen nicht erreichbar). Sie zählen bei keinem Kunden mit und würden den Node sonst
/// still vollschreiben. Entfernt wird nur, was das Panel nicht als Backup kennt UND entweder vom
/// Node als vorübergehend markiert ist oder auf einem aus Pterodactyl übernommenen Server liegt
/// (Reste von Umzügen vor dieser Markierung) – echte Kunden-Backups bleiben auch dann sicher, wenn
/// die Panel-Datenbank einmal aus einer älteren Sicherung zurückgespielt wurde. Nur fertige
/// Archive, älter als 24 Stunden; solange ein Umzug oder eine Übertragung läuft, nichts.
pub async fn leftover_worker(s: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(10 * 60)).await;
    loop {
        if let Err(e) = remove_leftovers(&s).await {
            tracing::warn!("Backup-Reste aufräumen: {e:#}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

async fn leftovers_of(s: &AppState, id: Uuid, node_id: Uuid, migrated: bool, cutoff: i64) -> anyhow::Result<()> {
    let Ok(list) = s.node_quick::<Vec<Value>>(node_id, &format!("/api/servers/{id}/backups")).await else { return Ok(()) };
    let node = s.node(node_id).await?;
    for b in list {
        let Some(bid) = b["id"].as_str().and_then(|v| v.parse::<Uuid>().ok()) else { continue };
        let old = b["finished_at"].as_i64().is_some_and(|t| t < cutoff);
        let temp = b["temp"].as_bool() == Some(true);
        if b["state"] == "running" || !old || !(temp || migrated) {
            continue;
        }
        let known: (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM backups WHERE id = $1)").bind(bid).fetch_one(&s.db).await?;
        if known.0 {
            continue;
        }
        let size = b["size_bytes"].as_u64().unwrap_or(0);
        match node.delete(&format!("/api/servers/{id}/backups/{bid}")).await {
            Ok(_) => {
                tracing::info!(server = %id, "Unbekanntes Archiv {bid} entfernt ({} MB)", size >> 20);
                s.audit(None, Some(id), "backup.leftover_removed", json!({ "archive": bid, "size_bytes": size })).await;
            }
            Err(e) => tracing::warn!(server = %id, "Unbekanntes Archiv {bid} nicht entfernt: {e}"),
        }
    }
    Ok(())
}

async fn remove_leftovers(s: &AppState) -> anyhow::Result<()> {
    if crate::jobs::running(s, "migrate", None).await || crate::jobs::running(s, "transfer", None).await {
        return Ok(());
    }
    let servers: Vec<(Uuid, Uuid, bool)> = sqlx::query_as(
        "SELECT v.id, v.node_id, EXISTS (SELECT 1 FROM migration_items m WHERE m.tenant_id = v.tenant_id AND m.kind = 'server' AND m.local_id = v.id)
           FROM servers_all v WHERE v.tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    let cutoff = chrono::Utc::now().timestamp() - 24 * 3600;
    // Mehrere Server gleichzeitig; ausgefallene Nodes werden übersprungen statt abgewartet.
    use futures_util::StreamExt;
    futures_util::stream::iter(servers)
        .for_each_concurrent(6, |(id, node_id, migrated)| async move {
            if let Err(e) = leftovers_of(s, id, node_id, migrated, cutoff).await {
                tracing::warn!(server = %id, "Backup-Reste: {e:#}");
            }
        })
        .await;
    Ok(())
}
