//! Backup der Panel-Datenbank (Kunden, Server-Zuordnungen, Einstellungen): täglich automatisch,
//! lokal aufbewahrt und – falls eingerichtet – zusätzlich im externen Backup-Speicher.
//!
//! Wiederherstellen: `nexo-panel restore-db <datei>` (gleicher PANEL_APP_KEY nötig, sonst sind
//! gespeicherte Geheimnisse wie Node-Tokens nicht lesbar).

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use chrono::{DateTime, Local, Timelike, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/db-backups", get(list).post(now))
        .route("/api/admin/db-backups/settings", put(settings))
        .route("/api/admin/db-backups/file/{name}", get(download))
}

fn dir(s: &AppState) -> PathBuf {
    s.cfg.state_dir.join("db-backups")
}

fn valid_name(n: &str) -> bool {
    n.starts_with("panel-") && n.ends_with(".dump") && n.len() < 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
}

/// Datenbank sichern. Liefert (Dateiname, Größe).
pub async fn run(s: &AppState) -> anyhow::Result<(String, u64)> {
    let d = dir(s);
    tokio::fs::create_dir_all(&d).await?;
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).await?;
    }
    let name = format!("panel-{}.dump", Utc::now().format("%Y%m%d-%H%M%S"));
    let tmp = d.join(format!("{name}.part"));
    let (url, password) = split_password(&std::env::var("PANEL_DATABASE_URL")?);
    // Passwort per Umgebung statt als Argument – Argumente sind für alle Benutzer in `ps` sichtbar.
    let out = tokio::process::Command::new("pg_dump")
        .args(["--format=custom", "--compress=6", "--no-owner", "--no-privileges"])
        .arg(format!("--file={}", tmp.display()))
        .arg(format!("--dbname={url}"))
        .env("PGPASSWORD", password)
        .env("PGCONNECT_TIMEOUT", "10")
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("pg_dump nicht gefunden ({e}) – bitte das Paket postgresql-client installieren"))?;
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!("pg_dump: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("Fehler"));
    }
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await?;
    }
    let file = d.join(&name);
    tokio::fs::rename(&tmp, &file).await?;
    let size = tokio::fs::metadata(&file).await?.len();

    let (keep,): (i32,) = sqlx::query_as("SELECT COALESCE((SELECT dbbackup_keep FROM panel_settings WHERE tenant_id = $1), 7)").bind(s.tenant_id).fetch_one(&s.db).await?;
    // Lokal nur die neuesten behalten.
    let mut names = local(s).await;
    names.sort();
    while names.len() > keep as usize {
        let old = names.remove(0);
        let _ = tokio::fs::remove_file(d.join(old.0)).await;
    }
    // Extern (falls eingerichtet): hochladen und doppelt so viele behalten.
    if let Some(st) = crate::routes::storage::storage(s).await {
        anyhow::ensure!(size <= 1 << 30, "Datenbank-Backup zu groß für den externen Speicher");
        // Außer Haus nur verschlüsselt (Schlüssel aus PANEL_APP_KEY) – der Speicheranbieter sieht keine Kundendaten.
        let key = format!("{}panel-db/{name}.enc", st.prefix);
        let sealed = s.secrets.seal_file(&tokio::fs::read(&file).await?)?;
        st.s3.put(&key, sealed).await.map_err(|e| anyhow::anyhow!("externer Speicher: {e:#}"))?;
        if let Ok(mut keys) = st.s3.list(&format!("{}panel-db/", st.prefix)).await {
            keys.sort();
            while keys.len() > keep as usize * 2 {
                let k = keys.remove(0);
                let _ = st.s3.delete(&k).await;
            }
        }
    }
    Ok((name, size))
}

async fn local(s: &AppState) -> Vec<(String, u64, DateTime<Utc>)> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir(s)).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().into_owned();
        if !valid_name(&name) {
            continue;
        }
        if let Ok(m) = e.metadata().await {
            out.push((name, m.len(), m.modified().map(DateTime::<Utc>::from).unwrap_or_else(|_| Utc::now())));
        }
    }
    out
}

async fn record(s: &AppState, error: Option<String>) {
    let _ = sqlx::query(
        "INSERT INTO panel_settings (tenant_id, dbbackup_last_at, dbbackup_last_error) VALUES ($1, now(), $2)
         ON CONFLICT (tenant_id) DO UPDATE SET dbbackup_last_at = now(), dbbackup_last_error = $2",
    )
    .bind(s.tenant_id)
    .bind(&error)
    .execute(&s.db)
    .await;
    if let Some(e) = error {
        crate::notify::admin_event(s, crate::notify::Event::PanelBackupFailed, None, &[("error", e.as_str())]).await;
    }
}

/// Täglich zur eingestellten Stunde (Ortszeit des Panels).
pub async fn worker(s: AppState) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        let row: Option<(bool, i32, Option<DateTime<Utc>>)> = sqlx::query_as("SELECT dbbackup_enabled, dbbackup_hour, dbbackup_last_at FROM panel_settings WHERE tenant_id = $1")
            .bind(s.tenant_id)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
        let (enabled, hour, last) = row.unwrap_or((true, 3, None));
        // Noch nie gesichert (neues Panel): gleich die erste Sicherung, nicht erst nachts.
        let due = enabled && (last.is_none() || (Local::now().hour() as i32 == hour && last.is_some_and(|l| Utc::now() - l > chrono::Duration::hours(20))));
        if due {
            let res = run(&s).await;
            if let Err(e) = &res {
                tracing::warn!("Backup der Panel-Datenbank: {e:#}");
            }
            record(&s, res.err().map(|e| format!("{e:#}"))).await;
        }
    }
}

async fn list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    type Row = (bool, i32, i32, Option<DateTime<Utc>>, Option<String>);
    let row: Option<Row> =
        sqlx::query_as("SELECT dbbackup_enabled, dbbackup_hour, dbbackup_keep, dbbackup_last_at, dbbackup_last_error FROM panel_settings WHERE tenant_id = $1").bind(s.tenant_id).fetch_optional(&s.db).await?;
    let (enabled, hour, keep, last_at, last_error) = row.unwrap_or((true, 3, 7, None, None));
    let mut files = local(&s).await;
    files.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(Json(json!({
        "enabled": enabled, "hour": hour, "keep": keep, "last_at": last_at, "last_error": last_error,
        "external": crate::routes::storage::storage(&s).await.is_some(),
        "files": files.into_iter().map(|(n, size, at)| json!({ "name": n, "size": size, "at": at })).collect::<Vec<_>>(),
        "restore": format!("nexo-panel restore-db {}/<datei>", dir(&s).display()),
    })))
}

async fn now(AdminUser(admin): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let res = run(&s).await;
    let err = res.as_ref().err().map(|e| format!("{e:#}"));
    record(&s, err.clone()).await;
    s.audit(Some(admin.id), None, "dbbackup.create", json!({ "ok": err.is_none() })).await;
    match res {
        Ok((name, size)) => Ok(Json(json!({ "name": name, "size": size }))),
        Err(_) => Err(ApiError::Node(err.unwrap_or_default())),
    }
}

#[derive(Deserialize)]
struct SettingsReq {
    enabled: bool,
    hour: i32,
    keep: i32,
}

async fn settings(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<SettingsReq>) -> ApiResult<StatusCode> {
    if !(0..=23).contains(&r.hour) || !(1..=90).contains(&r.keep) {
        return Err(bad("Uhrzeit 0–23, aufbewahren 1–90"));
    }
    sqlx::query(
        "INSERT INTO panel_settings (tenant_id, dbbackup_enabled, dbbackup_hour, dbbackup_keep) VALUES ($1, $2, $3, $4)
         ON CONFLICT (tenant_id) DO UPDATE SET dbbackup_enabled = $2, dbbackup_hour = $3, dbbackup_keep = $4",
    )
    .bind(s.tenant_id)
    .bind(r.enabled)
    .bind(r.hour)
    .bind(r.keep)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "dbbackup.settings", json!({ "enabled": r.enabled, "hour": r.hour, "keep": r.keep })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn download(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Response> {
    if crate::routes::admin::is_api_key(&admin) {
        return Err(ApiError::Forbidden);
    }
    if !valid_name(&name) {
        return Err(ApiError::NotFound);
    }
    let data = tokio::fs::read(dir(&s).join(&name)).await.map_err(|_| ApiError::NotFound)?;
    s.audit(Some(admin.id), None, "dbbackup.download", json!({ "file": name })).await;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], Body::from(data)).into_response())
}

/// CLI: Backup einspielen (vorher Panel stoppen).
/// Auch verschlüsselte Sicherungen aus dem externen Speicher (`….dump.enc`, gleicher PANEL_APP_KEY nötig).
pub async fn restore_cli(file: &str) -> anyhow::Result<()> {
    let (url, password) = split_password(&std::env::var("PANEL_DATABASE_URL")?);
    anyhow::ensure!(std::path::Path::new(file).is_file(), "Datei {file} nicht gefunden");
    let data = tokio::fs::read(file).await?;
    let mut plain_file = std::path::PathBuf::from(file);
    let mut temp = None;
    if data.starts_with(crate::crypto::FILE_MAGIC) {
        let key = std::env::var("PANEL_APP_KEY").map_err(|_| anyhow::anyhow!("PANEL_APP_KEY fehlt – wird zum Entschlüsseln gebraucht"))?;
        let plain = crate::crypto::SecretBox::from_hex(&key)?.open_file(&data)?;
        let p = std::env::temp_dir().join(format!("nexoforge-restore-{}.dump", uuid::Uuid::new_v4()));
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?;
            f.write_all(&plain)?;
        }
        plain_file = p.clone();
        temp = Some(p);
    }
    let st = tokio::process::Command::new("pg_restore")
        .args(["--clean", "--if-exists", "--no-owner", "--no-privileges", "--single-transaction"])
        .arg(format!("--dbname={url}"))
        .arg(&plain_file)
        .env("PGPASSWORD", password)
        .status()
        .await;
    if let Some(t) = temp {
        let _ = std::fs::remove_file(t);
    }
    anyhow::ensure!(st?.success(), "pg_restore ist fehlgeschlagen");
    Ok(())
}

/// Verbindungs-URL ohne Passwort + Passwort getrennt (für PGPASSWORD).
fn split_password(url: &str) -> (String, String) {
    let Ok(mut u) = reqwest::Url::parse(url) else { return (url.to_string(), String::new()) };
    let pw = u.password().map(percent_decode).unwrap_or_default();
    let _ = u.set_password(None);
    (u.to_string(), pw)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn password_not_in_args() {
        let (u, p) = super::split_password("postgres://nexo:p%40ss%2Fw@127.0.0.1:5432/nexo?sslmode=disable");
        assert_eq!(p, "p@ss/w");
        assert!(!u.contains("p%40ss") && u.contains("nexo@127.0.0.1:5432/nexo"), "{u}");
    }
}
