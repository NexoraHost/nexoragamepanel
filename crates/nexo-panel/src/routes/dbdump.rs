//! Datenbanken der Server mitsichern (bei jedem Backup) und mit dem Backup wiederherstellen.
//!
//! Die Abzüge erstellt das Panel mit den üblichen Werkzeugen (`mariadb-dump`/`mysqldump`,
//! `pg_dump`, `mongodump`). Sie werden noch beim Schreiben verschlüsselt (Format NXBK1, eigener
//! Schlüssel je Abzug, abgeleitet aus `PANEL_APP_KEY`) und liegen im Zustandsordner des Panels
//! bzw. im externen Backup-Speicher. Passwörter gehen nur über die Umgebung bzw. eine Datei mit
//! Rechten 0600 an die Werkzeuge, nie über die Befehlszeile.

use crate::{
    routes::databases::{ident_ok, load_host, Host},
    state::AppState,
};
use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use nexo_common::backupcrypt::{Key, Opener, Sealer};
use serde_json::{json, Value};
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use uuid::Uuid;

const DUMP_TIMEOUT: Duration = Duration::from_secs(3 * 60 * 60);
/// Bis zu dieser Größe ein einfacher Upload, darüber in Teilen.
const PART: u64 = 64 << 20;

fn server_dir(s: &AppState, server: Uuid) -> PathBuf {
    s.cfg.state_dir.join("db-dumps").join(server.to_string())
}

fn local_path(s: &AppState, server: Uuid, bid: Uuid, id: Uuid) -> PathBuf {
    server_dir(s, server).join(bid.to_string()).join(format!("{id}.nxbk"))
}

fn dump_key(s: &AppState, id: Uuid) -> Key {
    s.secrets.derive_key(format!("nexoforge-dbdump-v1:{id}").as_bytes())
}

fn remote_key(st: &crate::routes::storage::Storage, server: Uuid, bid: Uuid, id: Uuid) -> String {
    format!("{}{server}/{bid}.db/{id}.nxbk", st.prefix)
}

/// Erstes vorhandene Programm aus der Liste (Debian liefert z. B. `mariadb-dump` statt `mysqldump`).
fn tool(names: &[&str]) -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    for n in names {
        for dir in std::env::split_paths(&path) {
            let p = dir.join(n);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    bail!("{} ist auf dem Panel-Server nicht installiert", names.join(" bzw. "))
}

/// CA-Zertifikat der Node-MariaDB als Datei für `--ssl-ca`: Der Client verschlüsselt dann
/// zwingend und prüft Zertifikatskette und Adresse (`--ssl-verify-server-cert`).
fn mysql_ca(h: &Host) -> Result<Option<tempfile::NamedTempFile>> {
    let Some(ca) = &h.tls_ca else { return Ok(None) };
    let mut f = tempfile::Builder::new().prefix("nexo-dbca-").permissions(std::fs::Permissions::from_mode(0o600)).tempfile()?;
    f.write_all(ca.as_bytes())?;
    f.flush()?;
    Ok(Some(f))
}

/// MongoDB-Werkzeuge: Passwort per Konfigurationsdatei (0600), nicht auf der Befehlszeile.
fn mongo_config(h: &Host) -> Result<tempfile::NamedTempFile> {
    let mut f = tempfile::Builder::new().prefix("nexo-mongo-").permissions(std::fs::Permissions::from_mode(0o600)).tempfile()?;
    // JSON-Zeichenkette ist gültiges YAML und maskiert alle Sonderzeichen.
    writeln!(f, "password: {}", serde_json::to_string(&h.password)?)?;
    f.flush()?;
    Ok(f)
}

fn dump_cmd(h: &Host, db: &str) -> Result<(Command, Option<tempfile::NamedTempFile>)> {
    let port = h.port.to_string();
    Ok(match h.engine.as_str() {
        "mysql" => {
            let mut c = Command::new(tool(&["mariadb-dump", "mysqldump"])?);
            c.args(["--host", &h.host, "--port", &port, "--user", &h.username, "--single-transaction", "--quick", "--routines", "--triggers"]);
            let ca = mysql_ca(h)?;
            if let Some(f) = &ca {
                c.arg(format!("--ssl-ca={}", f.path().display())).arg("--ssl-verify-server-cert");
            }
            c.args(["--no-tablespaces", "--default-character-set=utf8mb4", db]).env("MYSQL_PWD", &h.password);
            (c, ca)
        }
        "postgres" => {
            let mut c = Command::new(tool(&["pg_dump"])?);
            c.args(["--host", &h.host, "--port", &port, "--username", &h.username, "--format=custom", "--no-owner", "--no-privileges", "--dbname", db]);
            c.env("PGPASSWORD", &h.password).env("PGCONNECT_TIMEOUT", "15");
            (c, None)
        }
        "mongodb" => {
            let cfg = mongo_config(h)?;
            let mut c = Command::new(tool(&["mongodump"])?);
            c.args(["--host", &h.host, "--port", &port, "--username", &h.username, "--authenticationDatabase", "admin", "--db", db, "--archive", "--gzip"]);
            c.arg(format!("--config={}", cfg.path().display()));
            (c, Some(cfg))
        }
        other => bail!("unbekannte Datenbank-Art {other}"),
    })
}

fn restore_cmd(h: &Host, db: &str, user: &str) -> Result<(Command, Option<tempfile::NamedTempFile>)> {
    let port = h.port.to_string();
    Ok(match h.engine.as_str() {
        "mysql" => {
            let mut c = Command::new(tool(&["mariadb", "mysql"])?);
            c.args(["--host", &h.host, "--port", &port, "--user", &h.username, "--default-character-set=utf8mb4"]);
            let ca = mysql_ca(h)?;
            if let Some(f) = &ca {
                c.arg(format!("--ssl-ca={}", f.path().display())).arg("--ssl-verify-server-cert");
            }
            c.arg(db).env("MYSQL_PWD", &h.password);
            (c, ca)
        }
        "postgres" => {
            let mut c = Command::new(tool(&["pg_restore"])?);
            // Objekte gehören danach dem Datenbank-Benutzer des Kunden.
            c.args(["--host", &h.host, "--port", &port, "--username", &h.username, "--dbname", db, "--no-owner", "--no-privileges", "--exit-on-error"]);
            c.arg(format!("--role={user}")).env("PGPASSWORD", &h.password).env("PGCONNECT_TIMEOUT", "15");
            (c, None)
        }
        "mongodb" => {
            let cfg = mongo_config(h)?;
            let mut c = Command::new(tool(&["mongorestore"])?);
            c.args(["--host", &h.host, "--port", &port, "--username", &h.username, "--authenticationDatabase", "admin", "--archive", "--gzip", "--drop"]);
            c.arg(format!("--nsInclude={db}.*")).arg(format!("--config={}", cfg.path().display()));
            (c, Some(cfg))
        }
        other => bail!("unbekannte Datenbank-Art {other}"),
    })
}

/// Letzte aussagekräftige Zeile der Fehlerausgabe (ohne Passwörter, die nie übergeben werden).
fn last_line(stderr: &[u8]) -> String {
    let t = String::from_utf8_lossy(stderr);
    t.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unbekannter Fehler").chars().take(300).collect()
}

/// Abzug erstellen und verschlüsselt nach `path` schreiben. Liefert die Dateigröße.
async fn dump_to_file(h: &Host, db: &str, path: &Path, key: Key) -> Result<u64> {
    anyhow::ensure!(ident_ok(db), "ungültiger Datenbankname");
    let (mut cmd, _cfg) = dump_cmd(h, db)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().context("Sicherungsprogramm starten")?;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut err).take(64 * 1024).read_to_end(&mut buf).await;
        buf
    });
    let tmp = path.with_extension("part");
    let mut file = tokio::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).await?;
    let gzip = h.engine == "mysql";
    let work = async {
        let mut sealer = Sealer::new(key);
        let mut gz = gzip.then(|| flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()));
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            let n = out.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            let plain = match gz.as_mut() {
                Some(g) => {
                    g.write_all(&chunk[..n])?;
                    std::mem::take(g.get_mut())
                }
                None => chunk[..n].to_vec(),
            };
            file.write_all(&sealer.push(&plain)).await?;
        }
        if let Some(g) = gz {
            file.write_all(&sealer.push(&g.finish()?)).await?;
        }
        file.write_all(&sealer.finish()).await?;
        file.sync_all().await?;
        let status = child.wait().await?;
        anyhow::Ok(status)
    };
    let status = match tokio::time::timeout(DUMP_TIMEOUT, work).await {
        Ok(r) => r,
        Err(_) => Err(anyhow!("dauerte zu lange")),
    };
    let stderr = err_task.await.unwrap_or_default();
    match status {
        Ok(st) if st.success() => {}
        Ok(_) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("{}", last_line(&stderr));
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    }
    tokio::fs::rename(&tmp, path).await?;
    Ok(tokio::fs::metadata(path).await?.len())
}

/// Datei in den externen Speicher laden (große Dateien in Teilen).
async fn upload(st: &crate::routes::storage::Storage, key: &str, path: &Path) -> Result<()> {
    let len = tokio::fs::metadata(path).await?.len();
    if len <= PART {
        return st.s3.put(key, tokio::fs::read(path).await?).await;
    }
    let upload_id = st.s3.create_multipart(key).await?;
    let res = async {
        let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?;
        let mut etags = Vec::new();
        let mut f = tokio::fs::File::open(path).await?;
        let n = len.div_ceil(PART);
        for i in 1..=n {
            let size = PART.min(len - (i - 1) * PART) as usize;
            let mut buf = vec![0u8; size];
            f.read_exact(&mut buf).await?;
            let url = st.s3.presign("PUT", key, &[("partNumber", i.to_string()), ("uploadId", upload_id.clone())], 3600, chrono::Utc::now())?;
            let r = client.put(url).body(buf).timeout(Duration::from_secs(3600)).send().await?;
            if !r.status().is_success() {
                bail!("Teil {i} – Speicher antwortet {}", r.status());
            }
            etags.push(r.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string());
        }
        st.s3.complete_multipart(key, &upload_id, &etags).await
    }
    .await;
    if res.is_err() {
        let _ = st.s3.abort_multipart(key, &upload_id).await;
    }
    res
}

/// Nach dem Anlegen eines Backups: Datenbanken des Servers im Hintergrund mitsichern.
pub fn spawn_backup(s: &AppState, server: Uuid, bid: Uuid) {
    let s = s.clone();
    tokio::spawn(async move {
        if let Err(e) = backup_all(&s, server, bid).await {
            tracing::warn!(%server, backup = %bid, "Datenbanken sichern: {e:#}");
        }
    });
}

type DbRow = (Uuid, Uuid, String, String, String, String, String);

async fn backup_all(s: &AppState, server: Uuid, bid: Uuid) -> Result<()> {
    let dbs: Vec<DbRow> = sqlx::query_as("SELECT id, host_id, label, db_name, username, password_enc, remote FROM server_databases WHERE server_id = $1 ORDER BY created_at")
        .bind(server)
        .fetch_all(&s.db)
        .await?;
    if dbs.is_empty() {
        return Ok(());
    }
    let dir = server_dir(s, server).join(bid.to_string());
    tokio::fs::create_dir_all(&dir).await?;
    for d in [s.cfg.state_dir.join("db-dumps"), server_dir(s, server), dir.clone()] {
        tokio::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).await?;
    }
    // Zeilen zuerst anlegen: die Backup-Liste zeigt sofort, dass Datenbanken mitgesichert werden.
    let mut jobs = Vec::new();
    for (dbid, host_id, label, db_name, username, password_enc, remote) in dbs {
        let id = Uuid::now_v7();
        let engine: Option<(String,)> = sqlx::query_as("SELECT engine FROM database_hosts WHERE id = $1").bind(host_id).fetch_optional(&s.db).await?;
        let engine = engine.map(|e| e.0).unwrap_or_default();
        sqlx::query(
            "INSERT INTO backup_databases (id, backup_id, server_id, database_id, host_id, engine, label, db_name, username, password_enc, remote)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(bid)
        .bind(server)
        .bind(dbid)
        .bind(host_id)
        .bind(&engine)
        .bind(&label)
        .bind(&db_name)
        .bind(&username)
        .bind(&password_enc)
        .bind(&remote)
        .execute(&s.db)
        .await?;
        jobs.push((id, host_id, db_name));
    }
    let storage = crate::routes::storage::storage(s).await;
    for (id, host_id, db_name) in jobs {
        let path = local_path(s, server, bid, id);
        let res = async {
            let h = load_host(s, host_id).await.map_err(|e| anyhow!("Datenbank-Server: {e}"))?;
            let size = dump_to_file(&h, &db_name, &path, dump_key(s, id)).await?;
            let mut rkey = None;
            if let Some(st) = &storage {
                let k = remote_key(st, server, bid, id);
                upload(st, &k, &path).await.context("externer Speicher")?;
                rkey = Some(k);
            }
            anyhow::Ok((size, rkey))
        }
        .await;
        // Backup inzwischen gelöscht? Dann nichts liegen lassen.
        let still: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM backup_databases WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
        match res {
            _ if still.is_none() => {
                let _ = tokio::fs::remove_file(&path).await;
                if let (Ok((_, Some(k))), Some(st)) = (&res, &storage) {
                    let _ = st.s3.delete(k).await;
                }
            }
            Ok((size, rkey)) => {
                let keep_local = storage.as_ref().is_none_or(|st| st.keep_local);
                if !keep_local {
                    let _ = tokio::fs::remove_file(&path).await;
                }
                sqlx::query("UPDATE backup_databases SET state = 'ok', size_bytes = $2, local = $3, remote_key = $4, error = NULL WHERE id = $1")
                    .bind(id)
                    .bind(size as i64)
                    .bind(keep_local)
                    .bind(rkey)
                    .execute(&s.db)
                    .await?;
            }
            Err(e) => {
                tracing::warn!(%server, database = %db_name, "Datenbank sichern: {e:#}");
                sqlx::query("UPDATE backup_databases SET state = 'failed', error = $2 WHERE id = $1").bind(id).bind(format!("{e:#}")).execute(&s.db).await?;
            }
        }
    }
    Ok(())
}

/// Abzüge eines Backups für die Backup-Liste.
pub async fn list_for(s: &AppState, bid: Uuid) -> Vec<Value> {
    let rows: Vec<(String, String, String, String, i64, Option<String>)> =
        sqlx::query_as("SELECT label, db_name, engine, state, size_bytes, error FROM backup_databases WHERE backup_id = $1 ORDER BY created_at").bind(bid).fetch_all(&s.db).await.unwrap_or_default();
    rows.into_iter()
        .map(|(label, db_name, engine, state, size, error)| json!({ "label": label, "database": db_name, "engine": engine, "state": state, "size_bytes": size, "error": error }))
        .collect()
}

/// Belegter Platz aller Abzüge eines Servers (zählt zum Backup-Speicher des Pakets).
pub async fn used_bytes(s: &AppState, server: Uuid) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT COALESCE(sum(size_bytes), 0)::BIGINT FROM backup_databases WHERE server_id = $1 AND state = 'ok'")
        .bind(server)
        .fetch_one(&s.db)
        .await
        .map_or(0, |r| r.0)
}

/// Abzüge eines Backups löschen (lokal und extern), bevor das Backup selbst gelöscht wird.
pub async fn delete_for_backup(s: &AppState, server: Uuid, bid: Uuid) -> Result<()> {
    let keys: Vec<(Option<String>,)> = sqlx::query_as("SELECT remote_key FROM backup_databases WHERE backup_id = $1").bind(bid).fetch_all(&s.db).await?;
    if keys.iter().any(|k| k.0.is_some()) {
        let st = crate::routes::storage::storage(s).await;
        for k in keys.into_iter().filter_map(|k| k.0) {
            match &st {
                Some(st) => st.s3.delete(&k).await.with_context(|| format!("Datenbank-Sicherung im externen Speicher nicht gelöscht ({k})"))?,
                None => tracing::warn!(%server, "Externe Datenbank-Sicherung {k} nicht gelöscht: Speicher nicht mehr eingerichtet"),
            }
        }
    }
    sqlx::query("DELETE FROM backup_databases WHERE backup_id = $1").bind(bid).execute(&s.db).await?;
    let _ = tokio::fs::remove_dir_all(server_dir(s, server).join(bid.to_string())).await;
    Ok(())
}

/// Beim endgültigen Löschen eines Servers: alle Abzüge entfernen.
/// Datenbank-Sicherungen eines Servers löschen (extern und lokal). Klappt das Löschen im
/// externen Speicher nicht, bleibt alles stehen und der Fehler wird gemeldet (neuer Versuch später).
pub async fn delete_for_server(s: &AppState, server: Uuid) -> Result<(), String> {
    let keys: Vec<(String,)> = sqlx::query_as("SELECT remote_key FROM backup_databases WHERE server_id = $1 AND remote_key IS NOT NULL").bind(server).fetch_all(&s.db).await.map_err(|e| e.to_string())?;
    if !keys.is_empty() {
        if let Some(st) = crate::routes::storage::storage(s).await {
            for (k,) in keys {
                if let Err(e) = st.s3.delete(&k).await {
                    tracing::warn!(%server, "Externe Datenbank-Sicherung {k} nicht gelöscht: {e:#}");
                    return Err(format!("Datenbank-Sicherung im externen Speicher: {e:#}"));
                }
            }
        }
    }
    let _ = sqlx::query("DELETE FROM backup_databases WHERE server_id = $1").bind(server).execute(&s.db).await;
    match tokio::fs::remove_dir_all(server_dir(s, server)).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Datenbank-Sicherungen auf dem Panel-Server: {e}")),
        _ => Ok(()),
    }
}

/// Hat das Backup wiederherstellbare Datenbank-Sicherungen?
pub async fn count_ok(s: &AppState, bid: Uuid) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT count(*) FROM backup_databases WHERE backup_id = $1 AND state = 'ok'").bind(bid).fetch_one(&s.db).await.map_or(0, |r| r.0)
}

/// Läuft für diesen Server gerade eine Sicherung oder Wiederherstellung von Datenbanken?
pub async fn busy(s: &AppState, server: Uuid) -> bool {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM backup_databases WHERE server_id = $1 AND state = 'running'").bind(server).fetch_one(&s.db).await.unwrap_or((0,));
    n > 0 || crate::jobs::running(s, "dbrestore", Some(server)).await
}

/// Datenbanken aus einem Backup wiederherstellen (im Hintergrund, Fortschritt als Auftrag).
pub async fn spawn_restore(s: &AppState, server: Uuid, bid: Uuid) -> Result<Uuid> {
    let job = crate::jobs::create(s, "dbrestore", Some(server), "Datenbanken werden wiederhergestellt …", json!({ "backup": bid })).await?;
    let s = s.clone();
    tokio::spawn(async move {
        let res = restore_all(&s, server, bid, job).await;
        match res {
            Ok(n) => crate::jobs::finish(&s, job, Ok(&format!("{n} Datenbank(en) wiederhergestellt"))).await,
            Err(e) => {
                tracing::warn!(%server, backup = %bid, "Datenbanken wiederherstellen: {e:#}");
                crate::jobs::finish(&s, job, Err(format!("{e:#}"))).await
            }
        }
    });
    Ok(job)
}

type DumpRow = (Uuid, Uuid, String, String, String, String, String, bool, Option<String>);

async fn restore_all(s: &AppState, server: Uuid, bid: Uuid, job: Uuid) -> Result<usize> {
    let dumps: Vec<DumpRow> = sqlx::query_as(
        "SELECT id, host_id, label, db_name, username, password_enc, remote, local, remote_key FROM backup_databases WHERE backup_id = $1 AND server_id = $2 AND state = 'ok' ORDER BY created_at",
    )
    .bind(bid)
    .bind(server)
    .fetch_all(&s.db)
    .await?;
    let mut failed = Vec::new();
    let mut done = 0;
    for (id, host_id, label, db_name, username, password_enc, remote, local, rkey) in dumps {
        crate::jobs::step(s, job, &format!("Datenbank „{label}“ wird wiederhergestellt …")).await;
        let res = async {
            // Ziel: dieselbe Datenbank des Servers; inzwischen gelöscht → mit alten Zugangsdaten neu anlegen.
            let target: Option<(Uuid, String)> =
                sqlx::query_as("SELECT host_id, username FROM server_databases WHERE server_id = $1 AND db_name = $2").bind(server).bind(&db_name).fetch_optional(&s.db).await?;
            let (target_host, target_user) = match target {
                Some(t) => t,
                None => {
                    crate::routes::databases::recreate(s, server, &crate::routes::databases::SavedDb { host_id, label: &label, db: &db_name, user: &username, password_enc: &password_enc, remote: &remote }).await.context("Datenbank neu anlegen")?;
                    (host_id, username.clone())
                }
            };
            let h = load_host(s, target_host).await.map_err(|e| anyhow!("Datenbank-Server: {e}"))?;
            let path = local_path(s, server, bid, id);
            let source = if local && path.exists() {
                Source::File(path)
            } else if let Some(k) = rkey.as_deref() {
                let st = crate::routes::storage::storage(s).await.ok_or_else(|| anyhow!("Externer Speicher ist nicht mehr eingerichtet"))?;
                Source::Url(st.s3.presign("GET", k, &[], 6 * 3600, chrono::Utc::now())?)
            } else {
                bail!("Sicherung liegt weder auf dem Panel noch im externen Speicher");
            };
            let key = dump_key(s, id);
            // Erst vollständig prüfen, dann leeren: ein beschädigter Abzug darf die Daten nicht löschen.
            feed(&source, key, h.engine == "mysql", None).await.context("Sicherung prüfen")?;
            crate::routes::databases::reset(&h, &db_name, &target_user).await.context("Datenbank leeren")?;
            import(&h, &db_name, &target_user, &source, key).await
        }
        .await;
        match res {
            Ok(()) => done += 1,
            Err(e) => failed.push(format!("{label}: {e:#}")),
        }
    }
    if !failed.is_empty() {
        bail!("{}", failed.join("; "));
    }
    Ok(done)
}

enum Source {
    File(PathBuf),
    Url(String),
}

/// Abzug lesen, entschlüsseln (und bei MySQL entpacken) und an `sink` geben; ohne `sink` nur prüfen.
async fn feed(source: &Source, key: Key, gunzip: bool, mut sink: Option<&mut tokio::process::ChildStdin>) -> Result<()> {
    let mut opener = Opener::new(key);
    let mut gz = gunzip.then(|| flate2::write::GzDecoder::new(Vec::new()));
    match source {
        Source::File(p) => {
            let mut f = tokio::fs::File::open(p).await?;
            let mut chunk = vec![0u8; 256 * 1024];
            loop {
                let n = f.read(&mut chunk).await?;
                if n == 0 {
                    break;
                }
                let plain = opener.push(&chunk[..n])?;
                emit(plain, &mut gz, &mut sink).await?;
            }
        }
        Source::Url(u) => {
            let resp = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?.get(u).timeout(DUMP_TIMEOUT).send().await?;
            if !resp.status().is_success() {
                bail!("Externer Speicher antwortet {}", resp.status());
            }
            let mut stream = resp.bytes_stream();
            while let Some(c) = stream.next().await {
                let plain = opener.push(&c?)?;
                emit(plain, &mut gz, &mut sink).await?;
            }
        }
    }
    let last = opener.finish()?;
    emit(last, &mut gz, &mut sink).await?;
    if let Some(g) = gz {
        let rest = g.finish()?;
        if let Some(w) = sink.as_mut() {
            w.write_all(&rest).await?;
        }
    }
    if let Some(w) = sink {
        w.shutdown().await?;
    }
    Ok(())
}

async fn emit(plain: Vec<u8>, gz: &mut Option<flate2::write::GzDecoder<Vec<u8>>>, sink: &mut Option<&mut tokio::process::ChildStdin>) -> Result<()> {
    let data = match gz.as_mut() {
        Some(g) => {
            g.write_all(&plain)?;
            std::mem::take(g.get_mut())
        }
        None => plain,
    };
    if let Some(w) = sink.as_mut() {
        w.write_all(&data).await?;
    }
    Ok(())
}

async fn import(h: &Host, db: &str, user: &str, source: &Source, key: Key) -> Result<()> {
    anyhow::ensure!(ident_ok(db) && ident_ok(user), "ungültiger Name");
    let (mut cmd, _cfg) = restore_cmd(h, db, user)?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().context("Wiederherstellungsprogramm starten")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut err).take(64 * 1024).read_to_end(&mut buf).await;
        buf
    });
    let fed = tokio::time::timeout(DUMP_TIMEOUT, feed(source, key, h.engine == "mysql", Some(&mut stdin))).await.map_err(|_| anyhow!("dauerte zu lange"))?;
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(600), child.wait()).await.map_err(|_| anyhow!("dauerte zu lange"))??;
    let stderr = err_task.await.unwrap_or_default();
    if !status.success() {
        bail!("{}", last_line(&stderr));
    }
    fed?;
    Ok(())
}
