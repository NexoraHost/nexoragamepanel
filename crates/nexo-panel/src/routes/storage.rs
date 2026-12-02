//! Einstellungen für den externen Backup-Speicher (S3-kompatibel).

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    s3::S3,
    state::AppState,
};
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/backup-storage", get(get_settings).put(put_settings).delete(remove))
        .route("/api/admin/backup-storage/test", post(test))
}

pub struct Storage {
    pub s3: S3,
    /// endet mit `/` oder ist leer
    pub prefix: String,
    pub keep_local: bool,
}

impl Storage {
    pub fn key(&self, server: uuid::Uuid, backup: uuid::Uuid) -> String {
        format!("{}{server}/{backup}.tar.gz", self.prefix)
    }
}

/// Aktiver externer Speicher (oder `None`).
pub async fn storage(s: &AppState) -> Option<Storage> {
    type Row = (String, String, String, String, String, String, bool, bool);
    let row: Option<Row> = sqlx::query_as(
        "SELECT endpoint, region, bucket, prefix, access_key, secret_enc, path_style, keep_local FROM backup_storage WHERE tenant_id = $1 AND enabled",
    )
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    let (endpoint, region, bucket, prefix, access_key, enc, path_style, keep_local) = row?;
    let secret_key = s.secrets.decrypt(&enc).ok()?;
    Some(Storage { s3: S3 { endpoint, region, bucket, access_key, secret_key, path_style }, prefix, keep_local })
}

fn clean_prefix(p: &str) -> Result<String, crate::error::ApiError> {
    let p = p.trim().trim_matches('/');
    if p.len() > 100 || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b)) || p.split('/').any(|c| c == "..") {
        return Err(bad("Ordner im Bucket: a–z, 0–9, - _ . /"));
    }
    Ok(if p.is_empty() { String::new() } else { format!("{p}/") })
}

async fn get_settings(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    type Row = (String, String, String, String, String, bool, bool, bool);
    let row: Option<Row> =
        sqlx::query_as("SELECT endpoint, region, bucket, prefix, access_key, path_style, keep_local, enabled FROM backup_storage WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (stats,): (Value,) = sqlx::query_as(
        "SELECT json_build_object('ok', count(*) FILTER (WHERE b.remote_state = 'ok'), 'pending', count(*) FILTER (WHERE b.remote_state IN ('pending', 'uploading')),
                                  'failed', count(*) FILTER (WHERE b.remote_state = 'failed'), 'bytes', COALESCE(sum(b.size_bytes) FILTER (WHERE b.remote_state = 'ok'), 0))
         FROM backups b JOIN servers v ON v.id = b.server_id WHERE v.tenant_id = $1",
    )
    .bind(s.tenant_id)
    .fetch_one(&s.db)
    .await?;
    Ok(Json(match row {
        Some((endpoint, region, bucket, prefix, access_key, path_style, keep_local, enabled)) => json!({
            "configured": true, "endpoint": endpoint, "region": region, "bucket": bucket, "prefix": prefix, "access_key": access_key,
            "path_style": path_style, "keep_local": keep_local, "enabled": enabled, "stats": stats,
        }),
        None => json!({ "configured": false, "stats": stats }),
    }))
}

#[derive(Deserialize)]
struct StorageReq {
    endpoint: String,
    region: String,
    bucket: String,
    #[serde(default)]
    prefix: String,
    access_key: String,
    /// Leer = unverändert
    #[serde(default)]
    secret_key: String,
    #[serde(default = "yes")]
    path_style: bool,
    #[serde(default = "yes")]
    keep_local: bool,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

async fn to_storage(s: &AppState, r: &StorageReq) -> ApiResult<(S3, String)> {
    let secret_key = if r.secret_key.is_empty() {
        let row: Option<(String, String, String)> =
            sqlx::query_as("SELECT secret_enc, endpoint, access_key FROM backup_storage WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
        match row {
            // Gespeicherten Schlüssel nur für denselben Speicher weiterverwenden – nie an einen anderen Endpunkt schicken.
            Some((_, ep, ak)) if ep != r.endpoint.trim().trim_end_matches('/') || ak != r.access_key.trim() => {
                return Err(bad("Speicher oder Zugangsschlüssel geändert – bitte den geheimen Schlüssel erneut eingeben"))
            }
            Some((enc, ..)) => s.secrets.decrypt(&enc)?,
            None => return Err(bad("Geheimer Schlüssel fehlt")),
        }
    } else {
        r.secret_key.clone()
    };
    let s3 = S3 {
        endpoint: r.endpoint.trim().trim_end_matches('/').to_string(),
        region: r.region.trim().to_string(),
        bucket: r.bucket.trim().to_string(),
        access_key: r.access_key.trim().to_string(),
        secret_key,
        path_style: r.path_style,
    };
    s3.validate().map_err(|e| bad(e.to_string()))?;
    Ok((s3, clean_prefix(&r.prefix)?))
}

async fn put_settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<StorageReq>) -> ApiResult<StatusCode> {
    let (s3, prefix) = to_storage(&s, &r).await?;
    // Nur speichern, wenn Schreiben und Löschen wirklich klappen.
    s3.test(&prefix).await.map_err(|e| bad(format!("Speicher-Test fehlgeschlagen: {e:#}")))?;
    sqlx::query(
        "INSERT INTO backup_storage (tenant_id, endpoint, region, bucket, prefix, access_key, secret_enc, path_style, keep_local, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (tenant_id) DO UPDATE SET endpoint = $2, region = $3, bucket = $4, prefix = $5, access_key = $6, secret_enc = $7,
             path_style = $8, keep_local = $9, enabled = $10, updated_at = now()",
    )
    .bind(s.tenant_id)
    .bind(&s3.endpoint)
    .bind(&s3.region)
    .bind(&s3.bucket)
    .bind(&prefix)
    .bind(&s3.access_key)
    .bind(s.secrets.encrypt(&s3.secret_key)?)
    .bind(s3.path_style)
    .bind(r.keep_local)
    .bind(r.enabled)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "backup_storage.update", json!({ "endpoint": s3.endpoint, "bucket": s3.bucket })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn test(AdminUser(_): AdminUser, State(s): State<AppState>, Json(r): Json<StorageReq>) -> ApiResult<Json<Value>> {
    let (s3, prefix) = to_storage(&s, &r).await?;
    Ok(Json(match s3.test(&prefix).await {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
    }))
}

async fn remove(AdminUser(admin): AdminUser, State(s): State<AppState>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM backup_storage WHERE tenant_id = $1").bind(s.tenant_id).execute(&s.db).await?;
    s.audit(Some(admin.id), None, "backup_storage.delete", json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}
