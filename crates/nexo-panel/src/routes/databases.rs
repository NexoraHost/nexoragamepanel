//! Datenbanken für Gameserver: MySQL/MariaDB (die meisten Plugins/Mods, FiveM, Rust …),
//! PostgreSQL (z. B. LuckPerms) und MongoDB (z. B. Bots, Node-Spiele).
//!
//! Der Hoster hinterlegt Datenbank-Server mit einem Verwaltungskonto; das Panel legt pro
//! Kunden-Datenbank einen eigenen Benutzer an, der nur auf diese eine Datenbank Rechte hat.
//! Alle Namen und Passwörter erzeugt das Panel selbst (nur a–z, 0–9, _) – nichts vom Kunden
//! landet ungeprüft in SQL-Befehlen.

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    routes::servers::load_perm,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{ConnectOptions, Connection, Executor};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use uuid::Uuid;

/// Server, für die gerade eine Datenbank angelegt wird. Anlegen dauert (externer Server) – ohne
/// diese Sperre kämen gleichzeitige Anfragen alle an der Limit-Prüfung vorbei.
static CREATING: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Default::default);

struct Creating(Uuid);
impl Drop for Creating {
    fn drop(&mut self) {
        CREATING.lock().unwrap().remove(&self.0);
    }
}
fn creating(server: Uuid) -> Option<Creating> {
    CREATING.lock().unwrap().insert(server).then_some(Creating(server))
}

const ENGINES: &[&str] = &["mysql", "postgres", "mongodb"];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/database-hosts", get(hosts_list).post(host_create))
        .route("/api/admin/database-hosts/{id}", put(host_update).delete(host_delete))
        .route("/api/admin/database-hosts/{id}/test", post(host_test))
        .route("/api/servers/{id}/databases", get(list).post(create))
        .route("/api/servers/{id}/databases/{dbid}", axum::routing::delete(remove))
        .route("/api/servers/{id}/databases/{dbid}/password", post(rotate))
}

// ---------------- Verbindung zu den Datenbank-Servern ----------------

#[derive(Clone)]
pub(crate) struct Host {
    pub(crate) engine: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) password: String,
    /// CA-Zertifikat (PEM) der Node-MariaDB: Verbindung nur verschlüsselt und mit geprüftem
    /// Zertifikat; Kunden-Konten für Zugriffe von außen bekommen REQUIRE SSL.
    pub(crate) tls_ca: Option<String>,
    /// Internes Netz der Gameserver auf demselben Node (MySQL-Host-Muster): dort zusätzlich ein
    /// Konto ohne TLS-Pflicht – viele Plugins können kein TLS, der Verkehr verlässt den Server nie.
    pub(crate) internal_host: Option<String>,
}

impl Host {
    /// Konto für einen externen Datenbank-Server des Hosters (ohne eigenes Zertifikat).
    pub(crate) fn plain(engine: String, host: String, port: u16, username: String, password: String) -> Self {
        Self { engine, host, port, username, password, tls_ca: None, internal_host: None }
    }

    /// Verbindung zu MySQL/MariaDB: mit hinterlegtem CA-Zertifikat zwingend TLS, Kette UND Adresse
    /// werden geprüft (das Zertifikat des Nodes enthält alle seine Adressen).
    /// Hinweis: `VerifyCa` (ohne Adressprüfung) geht mit sqlx 0.8 + rustls 0.23.2x nicht zuverlässig.
    pub(crate) fn mysql_options(&self) -> sqlx::mysql::MySqlConnectOptions {
        let o = sqlx::mysql::MySqlConnectOptions::new().host(&self.host).port(self.port).username(&self.username).password(&self.password).disable_statement_logging();
        match &self.tls_ca {
            Some(ca) => o.ssl_mode(sqlx::mysql::MySqlSslMode::VerifyIdentity).ssl_ca_from_pem(ca.as_bytes().to_vec()),
            None => o.ssl_mode(sqlx::mysql::MySqlSslMode::Preferred),
        }
    }

    /// Zusätzliches Konto im internen Netz (nur wenn sinnvoll und gültig).
    fn internal_for(&self, remote: &str) -> Option<&str> {
        self.internal_host.as_deref().filter(|i| remote == "%" && self.tls_ca.is_some() && internal_ok(i))
    }
}

/// Gültiges PEM-Zertifikat (grobe Prüfung; die eigentliche Prüfung macht TLS beim Verbinden).
pub(crate) fn pem_ok(v: &str) -> bool {
    v.len() <= 16 * 1024 && v.trim_start().starts_with("-----BEGIN CERTIFICATE-----") && v.trim_end().ends_with("-----END CERTIFICATE-----")
}

/// Internes Netz als MySQL-Host-Muster `a.b.c.d/m.m.m.m` (nur IPv4-Ziffern und Punkte).
pub(crate) fn internal_ok(v: &str) -> bool {
    let Some((ip, mask)) = v.split_once('/') else { return false };
    ip.parse::<std::net::Ipv4Addr>().is_ok() && mask.parse::<std::net::Ipv4Addr>().is_ok()
}

/// Nur a–z, 0–9 und _ (Datenbank- und Benutzernamen, die das Panel erzeugt).
pub(crate) fn ident_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// MySQL-Herkunft: `%` oder IP/Netz-Muster aus Ziffern, Hex, `.`, `:`, `%`, `/`.
fn remote_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 60 && v.bytes().all(|b| b.is_ascii_hexdigit() || b".:%/".contains(&b))
}

fn password() -> String {
    // Nur Buchstaben/Ziffern: sicher in Verbindungs-URLs und SQL.
    crate::crypto::random_token(24).chars().filter(char::is_ascii_alphanumeric).collect()
}

enum Op<'a> {
    Test,
    Create { db: &'a str, user: &'a str, pw: &'a str, remote: &'a str },
    Drop { db: &'a str, user: &'a str, remote: &'a str },
    Password { user: &'a str, pw: &'a str, remote: &'a str },
}

/// Verbindung mit dem Verwaltungskonto prüfen.
pub(crate) async fn test_host(h: &Host) -> anyhow::Result<()> {
    run(h, Op::Test).await
}

async fn run(h: &Host, op: Op<'_>) -> anyhow::Result<()> {
    // Doppelte Absicherung: Bezeichner werden nie aus Kundeneingaben übernommen, trotzdem prüfen.
    match &op {
        Op::Create { db, user, pw, remote } => anyhow::ensure!(ident_ok(db) && ident_ok(user) && pw.bytes().all(|b| b.is_ascii_alphanumeric()) && remote_ok(remote)),
        Op::Drop { db, user, remote } => anyhow::ensure!(ident_ok(db) && ident_ok(user) && remote_ok(remote)),
        Op::Password { user, pw, remote } => anyhow::ensure!(ident_ok(user) && pw.bytes().all(|b| b.is_ascii_alphanumeric()) && remote_ok(remote)),
        Op::Test => {}
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        match h.engine.as_str() {
            "mysql" => mysql(h, op).await,
            "postgres" => postgres(h, op).await,
            "mongodb" => mongo(h, op).await,
            other => anyhow::bail!("unbekannte Datenbank-Art {other}"),
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("Datenbank-Server antwortet nicht"))?
}

async fn mysql(h: &Host, op: Op<'_>) -> anyhow::Result<()> {
    let opts = h.mysql_options();
    let mut c = tokio::time::timeout(CONNECT_TIMEOUT, opts.connect()).await.map_err(|_| anyhow::anyhow!("Verbindung dauert zu lange"))??;
    match op {
        Op::Test => {
            c.execute("SELECT 1").await?;
        }
        Op::Create { db, user, pw, remote } => {
            let internal = h.internal_for(remote);
            // Mit eigenem Zertifikat: von außen nur verschlüsselt.
            let require = if h.tls_ca.is_some() { " REQUIRE SSL" } else { "" };
            c.execute(format!("CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci").as_str()).await?;
            let res = async {
                c.execute(format!("CREATE USER '{user}'@'{remote}' IDENTIFIED BY '{pw}'{require} WITH MAX_USER_CONNECTIONS 50").as_str()).await?;
                c.execute(format!("GRANT ALL PRIVILEGES ON `{db}`.* TO '{user}'@'{remote}'").as_str()).await?;
                if let Some(net) = internal {
                    c.execute(format!("CREATE USER '{user}'@'{net}' IDENTIFIED BY '{pw}' WITH MAX_USER_CONNECTIONS 50").as_str()).await?;
                    c.execute(format!("GRANT ALL PRIVILEGES ON `{db}`.* TO '{user}'@'{net}'").as_str()).await?;
                }
                anyhow::Ok(())
            }
            .await;
            if let Err(e) = res {
                let _ = c.execute(format!("DROP USER IF EXISTS '{user}'@'{remote}'").as_str()).await;
                if let Some(net) = internal {
                    let _ = c.execute(format!("DROP USER IF EXISTS '{user}'@'{net}'").as_str()).await;
                }
                let _ = c.execute(format!("DROP DATABASE IF EXISTS `{db}`").as_str()).await;
                return Err(e);
            }
        }
        Op::Drop { db, user, remote } => {
            c.execute(format!("DROP USER IF EXISTS '{user}'@'{remote}'").as_str()).await?;
            if let Some(net) = h.internal_for(remote) {
                c.execute(format!("DROP USER IF EXISTS '{user}'@'{net}'").as_str()).await?;
            }
            c.execute(format!("DROP DATABASE IF EXISTS `{db}`").as_str()).await?;
        }
        Op::Password { user, pw, remote } => {
            c.execute(format!("ALTER USER '{user}'@'{remote}' IDENTIFIED BY '{pw}'").as_str()).await?;
            if let Some(net) = h.internal_for(remote) {
                c.execute(format!("ALTER USER IF EXISTS '{user}'@'{net}' IDENTIFIED BY '{pw}'").as_str()).await?;
            }
        }
    }
    let _ = c.close().await;
    Ok(())
}

async fn postgres(h: &Host, op: Op<'_>) -> anyhow::Result<()> {
    let opts = sqlx::postgres::PgConnectOptions::new()
        .host(&h.host)
        .port(h.port)
        .username(&h.username)
        .password(&h.password)
        .database("postgres")
        .ssl_mode(sqlx::postgres::PgSslMode::Prefer)
        .disable_statement_logging();
    let mut c = tokio::time::timeout(CONNECT_TIMEOUT, opts.connect()).await.map_err(|_| anyhow::anyhow!("Verbindung dauert zu lange"))??;
    match op {
        Op::Test => {
            c.execute("SELECT 1").await?;
        }
        Op::Create { db, user, pw, .. } => {
            c.execute(format!("CREATE ROLE \"{user}\" LOGIN PASSWORD '{pw}' CONNECTION LIMIT 50").as_str()).await?;
            let res = async {
                c.execute(format!("GRANT \"{user}\" TO CURRENT_USER").as_str()).await.ok(); // nötig für OWNER (ältere Versionen)
                c.execute(format!("CREATE DATABASE \"{db}\" OWNER \"{user}\" ENCODING 'UTF8' TEMPLATE template0").as_str()).await?;
                // Andere Benutzer dürfen sich nicht einmal verbinden.
                c.execute(format!("REVOKE ALL ON DATABASE \"{db}\" FROM PUBLIC").as_str()).await?;
                anyhow::Ok(())
            }
            .await;
            if let Err(e) = res {
                let _ = c.execute(format!("DROP DATABASE IF EXISTS \"{db}\"").as_str()).await;
                let _ = c.execute(format!("DROP ROLE IF EXISTS \"{user}\"").as_str()).await;
                return Err(e);
            }
        }
        Op::Drop { db, user, .. } => {
            c.execute(format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)").as_str()).await?;
            c.execute(format!("DROP ROLE IF EXISTS \"{user}\"").as_str()).await?;
        }
        Op::Password { user, pw, .. } => {
            c.execute(format!("ALTER ROLE \"{user}\" PASSWORD '{pw}'").as_str()).await?;
        }
    }
    let _ = c.close().await;
    Ok(())
}

async fn mongo(h: &Host, op: Op<'_>) -> anyhow::Result<()> {
    use mongodb::{
        bson::doc,
        options::{ClientOptions, Credential, ServerAddress},
        Client,
    };
    let opts = ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp { host: h.host.clone(), port: Some(h.port) }])
        .credential(Credential::builder().username(h.username.clone()).password(h.password.clone()).source("admin".to_string()).build())
        .connect_timeout(CONNECT_TIMEOUT)
        .server_selection_timeout(CONNECT_TIMEOUT)
        .direct_connection(true)
        .app_name("NexoraGamePanel".to_string())
        .build();
    let client = Client::with_options(opts)?;
    match op {
        Op::Test => {
            client.database("admin").run_command(doc! { "ping": 1 }).await?;
        }
        Op::Create { db, user, pw, .. } => {
            // Benutzer gehört zur eigenen Datenbank und hat nur dort Rechte.
            client.database(db).run_command(doc! { "createUser": user, "pwd": pw, "roles": [{ "role": "dbOwner", "db": db }] }).await?;
        }
        Op::Drop { db, user, .. } => {
            let d = client.database(db);
            if let Err(e) = d.run_command(doc! { "dropUser": user }).await {
                if !e.to_string().contains("not found") {
                    return Err(e.into());
                }
            }
            d.drop().await?;
        }
        // MongoDB-Benutzer gehören zu ihrer Datenbank – Passwort daher über `mongo_password`.
        Op::Password { .. } => anyhow::bail!("intern: MongoDB-Passwort über mongo_password ändern"),
    }
    client.shutdown().await;
    Ok(())
}

/// MongoDB: Passwort im Kontext der Datenbank des Benutzers ändern.
async fn mongo_password(h: &Host, db: &str, user: &str, pw: &str) -> anyhow::Result<()> {
    use mongodb::{
        bson::doc,
        options::{ClientOptions, Credential, ServerAddress},
        Client,
    };
    anyhow::ensure!(ident_ok(db) && ident_ok(user) && pw.bytes().all(|b| b.is_ascii_alphanumeric()));
    let opts = ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp { host: h.host.clone(), port: Some(h.port) }])
        .credential(Credential::builder().username(h.username.clone()).password(h.password.clone()).source("admin".to_string()).build())
        .connect_timeout(CONNECT_TIMEOUT)
        .server_selection_timeout(CONNECT_TIMEOUT)
        .direct_connection(true)
        .build();
    let client = Client::with_options(opts)?;
    client.database(db).run_command(doc! { "updateUser": user, "pwd": pw }).await?;
    client.shutdown().await;
    Ok(())
}

// ---------------- Datenbank-Server (Admin) ----------------

type HostRow = (Uuid, String, String, String, i32, String, String, String, i32, Option<String>, i32, Option<Uuid>, i64);

pub(crate) async fn load_host(s: &AppState, id: Uuid) -> ApiResult<Host> {
    type Row = (String, String, i32, String, String, Option<String>, Option<String>);
    let r: Option<Row> =
        sqlx::query_as("SELECT engine, host, port, username, password_enc, tls_ca, internal_host FROM database_hosts WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(s.tenant_id)
            .fetch_optional(&s.db)
            .await?;
    let (engine, host, port, username, enc, tls_ca, internal_host) = r.ok_or(ApiError::NotFound)?;
    Ok(Host { engine, host, port: port as u16, username, password: s.secrets.decrypt(&enc)?, tls_ca, internal_host })
}

async fn hosts_list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<HostRow> = sqlx::query_as(
        "SELECT h.id, h.name, h.engine, h.host, h.port, h.username, h.public_host, h.public_host, h.public_port, h.web_url, h.max_databases, h.node_id,
                (SELECT count(*) FROM server_databases d WHERE d.host_id = h.id)
         FROM database_hosts h WHERE h.tenant_id = $1 ORDER BY h.engine, h.name",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, engine, host, port, username, public_host, _, public_port, web_url, max, node_id, count)| {
                json!({ "id": id, "name": name, "engine": engine, "host": host, "port": port, "username": username, "public_host": public_host,
                        "public_port": public_port, "web_url": web_url, "max_databases": max, "node_id": node_id, "databases": count })
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct HostReq {
    name: String,
    engine: String,
    host: String,
    port: Option<u16>,
    username: String,
    /// Beim Bearbeiten leer = unverändert.
    #[serde(default)]
    password: String,
    #[serde(default)]
    public_host: String,
    public_port: Option<u16>,
    #[serde(default)]
    web_url: Option<String>,
    #[serde(default)]
    max_databases: i32,
    #[serde(default)]
    node_id: Option<Uuid>,
}

struct CleanHost {
    name: String,
    engine: String,
    host: String,
    port: u16,
    username: String,
    public_host: String,
    public_port: u16,
    web_url: Option<String>,
    max_databases: i32,
}

fn clean_host(r: &HostReq) -> ApiResult<CleanHost> {
    if !ENGINES.contains(&r.engine.as_str()) {
        return Err(bad("Art: mysql, postgres oder mongodb"));
    }
    let host_ok = |h: &str| !h.is_empty() && h.len() <= 253 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    if r.name.trim().is_empty() || r.name.len() > 60 || !host_ok(r.host.trim()) || r.username.trim().is_empty() || r.username.len() > 100 {
        return Err(bad("Name (bis 60 Zeichen), Adresse und Benutzer angeben"));
    }
    let default_port = match r.engine.as_str() {
        "mysql" => 3306,
        "postgres" => 5432,
        _ => 27017,
    };
    let port = r.port.unwrap_or(default_port);
    let public_host = if r.public_host.trim().is_empty() { r.host.trim().to_string() } else { r.public_host.trim().to_string() };
    if !host_ok(&public_host) {
        return Err(bad("Öffentliche Adresse ungültig"));
    }
    let web_url = r.web_url.as_deref().map(str::trim).filter(|u| !u.is_empty()).map(str::to_string);
    if web_url.as_deref().is_some_and(|u| !(u.starts_with("https://") || u.starts_with("http://")) || u.len() > 300 || u.contains(['"', '<', '>', ' '])) {
        return Err(bad("Weboberfläche: http(s)-Adresse"));
    }
    if !(0..=100_000).contains(&r.max_databases) {
        return Err(bad("Höchstzahl 0–100000 (0 = unbegrenzt)"));
    }
    Ok(CleanHost {
        name: r.name.trim().into(),
        engine: r.engine.clone(),
        host: r.host.trim().into(),
        port,
        username: r.username.trim().into(),
        public_host,
        public_port: r.public_port.unwrap_or(port),
        web_url,
        max_databases: r.max_databases,
    })
}

async fn host_create(AdminUser(admin): AdminUser, State(s): State<AppState>, Json(r): Json<HostReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let c = clean_host(&r)?;
    if r.password.is_empty() || r.password.len() > 500 {
        return Err(bad("Passwort angeben"));
    }
    // Erst prüfen, ob das Panel sich verbinden kann.
    let h = Host::plain(c.engine.clone(), c.host.clone(), c.port, c.username.clone(), r.password.clone());
    run(&h, Op::Test).await.map_err(|e| bad(format!("Verbindung fehlgeschlagen: {e:#}")))?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO database_hosts (id, tenant_id, name, engine, host, port, username, password_enc, public_host, public_port, web_url, max_databases, node_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&c.name)
    .bind(&c.engine)
    .bind(&c.host)
    .bind(c.port as i32)
    .bind(&c.username)
    .bind(s.secrets.encrypt(&r.password)?)
    .bind(&c.public_host)
    .bind(c.public_port as i32)
    .bind(&c.web_url)
    .bind(c.max_databases)
    .bind(r.node_id)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "database_host.create", json!({ "host": id, "engine": c.engine })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn host_update(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<HostReq>) -> ApiResult<StatusCode> {
    let old = load_host(&s, id).await?;
    let c = clean_host(&r)?;
    if c.engine != old.engine {
        return Err(bad("Die Art eines Datenbank-Servers lässt sich nicht ändern"));
    }
    let password = if r.password.is_empty() { old.password.clone() } else { r.password.clone() };
    // Zertifikat und internes Netz bleiben (gehören zum Datenbank-Server, nicht zum Formular).
    let h = Host { engine: c.engine.clone(), host: c.host.clone(), port: c.port, username: c.username.clone(), password: password.clone(), tls_ca: old.tls_ca.clone(), internal_host: old.internal_host.clone() };
    run(&h, Op::Test).await.map_err(|e| bad(format!("Verbindung fehlgeschlagen: {e:#}")))?;
    sqlx::query(
        "UPDATE database_hosts SET name = $3, host = $4, port = $5, username = $6, password_enc = $7, public_host = $8, public_port = $9, web_url = $10, max_databases = $11, node_id = $12
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&c.name)
    .bind(&c.host)
    .bind(c.port as i32)
    .bind(&c.username)
    .bind(s.secrets.encrypt(&password)?)
    .bind(&c.public_host)
    .bind(c.public_port as i32)
    .bind(&c.web_url)
    .bind(c.max_databases)
    .bind(r.node_id)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "database_host.update", json!({ "host": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn host_delete(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    load_host(&s, id).await?;
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM server_databases WHERE host_id = $1").bind(id).fetch_one(&s.db).await?;
    if n > 0 {
        return Err(ApiError::Conflict(format!("Auf diesem Server liegen noch {n} Kunden-Datenbanken")));
    }
    sqlx::query("DELETE FROM database_hosts WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).execute(&s.db).await?;
    s.audit(Some(admin.id), None, "database_host.delete", json!({ "host": id })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn host_test(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let h = load_host(&s, id).await?;
    Ok(Json(match run(&h, Op::Test).await {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
    }))
}

// ---------------- Datenbanken der Kunden ----------------

type DbRow = (Uuid, String, String, String, String, String, String, i32, Option<String>, DateTime<Utc>, Uuid, bool, Option<Uuid>);

async fn list(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "databases").await?;
    let rows: Vec<DbRow> = sqlx::query_as(
        "SELECT d.id, d.label, h.engine, d.db_name, d.username, d.password_enc, h.public_host, h.public_port, h.web_url, d.created_at, d.host_id,
                h.tls_ca IS NOT NULL, h.node_id
         FROM server_databases d JOIN database_hosts h ON h.id = d.host_id WHERE d.server_id = $1 ORDER BY d.created_at",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let engines: Vec<(String,)> = sqlx::query_as("SELECT DISTINCT engine FROM database_hosts WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await?;
    let mut out = Vec::new();
    for (dbid, label, engine, db, username, enc, host, port, web_url, created_at, _, tls, host_node) in rows {
        // Mit Zertifikat: von außen nur verschlüsselt. Der Gameserver selbst braucht TLS nur,
        // wenn die Datenbank auf einem anderen Node liegt (sonst internes Netz, ohne TLS).
        let tls_from_server = tls && host_node != Some(row.node_id);
        // Demo: Zugangsdaten nicht zeigen (sonst ließe sich die Datenbank von außen ändern).
        let pw = if crate::demo::enabled(&s) { "••••••••".to_string() } else { s.secrets.decrypt(&enc)? };
        let url = match engine.as_str() {
            "mysql" => format!("mysql://{username}:{pw}@{host}:{port}/{db}"),
            "postgres" => format!("postgresql://{username}:{pw}@{host}:{port}/{db}"),
            _ => format!("mongodb://{username}:{pw}@{host}:{port}/{db}?authSource={db}"),
        };
        let jdbc = match engine.as_str() {
            "mysql" => Some(format!("jdbc:mysql://{host}:{port}/{db}")),
            "postgres" => Some(format!("jdbc:postgresql://{host}:{port}/{db}")),
            _ => None,
        };
        out.push(json!({ "id": dbid, "label": label, "engine": engine, "database": db, "username": username, "password": pw,
                         "host": host, "port": port, "web_url": web_url, "url": url, "jdbc": jdbc, "created_at": created_at,
                         "tls_required": tls, "tls_from_server": tls_from_server }));
    }
    Ok(Json(json!({ "limit": row.database_limit, "engines": engines.into_iter().map(|e| e.0).collect::<Vec<_>>(), "databases": out })))
}

#[derive(Deserialize)]
struct CreateReq {
    /// Kurzname, z. B. `luckperms`
    label: String,
    #[serde(default = "default_engine")]
    engine: String,
}

fn default_engine() -> String {
    "mysql".into()
}

async fn create(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<CreateReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "databases").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let label = req.label.trim().to_lowercase();
    if !(1..=20).contains(&label.len()) || !ident_ok(&label) {
        return Err(bad("Name: 1–20 Zeichen, nur a–z, 0–9 und _"));
    }
    if !ENGINES.contains(&req.engine.as_str()) {
        return Err(bad("Art: mysql, postgres oder mongodb"));
    }
    let Some(_busy) = creating(id) else {
        return Err(ApiError::Conflict("Es wird gerade schon eine Datenbank angelegt – bitte kurz warten".into()));
    };
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM server_databases WHERE server_id = $1").bind(id).fetch_one(&s.db).await?;
    if row.database_limit <= 0 {
        return Err(ApiError::Denied("Dein Paket enthält keine Datenbanken".into()));
    }
    if count >= row.database_limit as i64 {
        return Err(ApiError::Conflict(format!("Datenbank-Limit erreicht ({})", row.database_limit)));
    }
    // Datenbank-Server: zuerst einer am selben Node, dann der am wenigsten belegte mit freiem Platz.
    let host: Option<(Uuid,)> = sqlx::query_as(
        "SELECT h.id FROM database_hosts h
         WHERE h.tenant_id = $1 AND h.engine = $2
           AND (h.max_databases = 0 OR (SELECT count(*) FROM server_databases d WHERE d.host_id = h.id) < h.max_databases)
         ORDER BY (h.node_id = $3) DESC NULLS LAST, (SELECT count(*) FROM server_databases d WHERE d.host_id = h.id), h.created_at LIMIT 1",
    )
    .bind(s.tenant_id)
    .bind(&req.engine)
    .bind(row.node_id)
    .fetch_optional(&s.db)
    .await?;
    let Some((host_id,)) = host else {
        return Err(ApiError::Conflict("Für diese Datenbank-Art ist gerade kein Datenbank-Server frei – bitte den Support fragen".into()));
    };
    let full = row.id.simple().to_string();
    let short = &full[..8];
    let mut db_name = format!("s{short}_{label}");
    // Zwei Server mit gleichem Anfang der ID: nie die Datenbank eines anderen Kunden treffen.
    let (taken,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM server_databases WHERE host_id = $1 AND db_name = $2)").bind(host_id).bind(&db_name).fetch_one(&s.db).await?;
    if taken {
        db_name = format!("s{}_{label}", &full[..20]);
    }
    let (exists,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM server_databases WHERE server_id = $1 AND label = $2)").bind(id).bind(&label).fetch_one(&s.db).await?;
    if exists {
        return Err(bad("Eine Datenbank mit diesem Namen gibt es schon"));
    }
    let suffix: String = crate::crypto::random_token(16).chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).take(6).collect();
    let username = format!("u{short}_{suffix}");
    let pw = password();
    let h = load_host(&s, host_id).await?;
    run(&h, Op::Create { db: &db_name, user: &username, pw: &pw, remote: "%" }).await.map_err(|e| {
        tracing::warn!(server = %id, "Datenbank anlegen: {e:#}");
        ApiError::Node(format!("Datenbank konnte nicht angelegt werden: {e:#}"))
    })?;
    let dbid = Uuid::now_v7();
    let res = sqlx::query("INSERT INTO server_databases (id, server_id, host_id, label, db_name, username, password_enc) VALUES ($1, $2, $3, $4, $5, $6, $7)")
        .bind(dbid)
        .bind(id)
        .bind(host_id)
        .bind(&label)
        .bind(&db_name)
        .bind(&username)
        .bind(s.secrets.encrypt(&pw)?)
        .execute(&s.db)
        .await;
    if let Err(e) = res {
        let _ = run(&h, Op::Drop { db: &db_name, user: &username, remote: "%" }).await;
        return Err(e.into());
    }
    s.audit(Some(user.id), Some(id), "database.create", json!({ "database": db_name, "engine": req.engine })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": dbid, "database": db_name, "username": username }))))
}

async fn find_db(s: &AppState, server: Uuid, dbid: Uuid) -> ApiResult<(Uuid, String, String, String)> {
    let r: Option<(Uuid, String, String, String)> =
        sqlx::query_as("SELECT host_id, db_name, username, remote FROM server_databases WHERE id = $1 AND server_id = $2").bind(dbid).bind(server).fetch_optional(&s.db).await?;
    r.ok_or(ApiError::NotFound)
}

async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, dbid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "databases").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (host_id, db, username, remote) = find_db(&s, id, dbid).await?;
    let h = load_host(&s, host_id).await?;
    run(&h, Op::Drop { db: &db, user: &username, remote: &remote }).await.map_err(|e| ApiError::Node(format!("Datenbank konnte nicht gelöscht werden: {e:#}")))?;
    sqlx::query("DELETE FROM server_databases WHERE id = $1").bind(dbid).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "database.delete", json!({ "database": db })).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn rotate(user: CurrentUser, State(s): State<AppState>, Path((id, dbid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "databases").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let (host_id, db, username, remote) = find_db(&s, id, dbid).await?;
    let h = load_host(&s, host_id).await?;
    let pw = password();
    let res = if h.engine == "mongodb" { mongo_password(&h, &db, &username, &pw).await } else { run(&h, Op::Password { user: &username, pw: &pw, remote: &remote }).await };
    res.map_err(|e| ApiError::Node(format!("Passwort konnte nicht geändert werden: {e:#}")))?;
    sqlx::query("UPDATE server_databases SET password_enc = $2 WHERE id = $1").bind(dbid).bind(s.secrets.encrypt(&pw)?).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "database.password", json!({ "database": db })).await;
    Ok(Json(json!({ "password": pw })))
}

/// Datenbank leeren (für das Wiederherstellen aus einem Backup): löschen und leer neu anlegen.
/// Benutzer und Rechte bleiben erhalten.
pub(crate) async fn reset(h: &Host, db: &str, user: &str) -> anyhow::Result<()> {
    anyhow::ensure!(ident_ok(db) && ident_ok(user));
    tokio::time::timeout(Duration::from_secs(120), async {
        match h.engine.as_str() {
            "mysql" => {
                let mut c = h.mysql_options().connect().await?;
                // Rechte auf Datenbank-Ebene (GRANT … ON `db`.*) überdauern DROP DATABASE.
                c.execute(format!("DROP DATABASE IF EXISTS `{db}`").as_str()).await?;
                c.execute(format!("CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci").as_str()).await?;
                let _ = c.close().await;
            }
            "postgres" => {
                let opts = sqlx::postgres::PgConnectOptions::new()
                    .host(&h.host)
                    .port(h.port)
                    .username(&h.username)
                    .password(&h.password)
                    .database("postgres")
                    .ssl_mode(sqlx::postgres::PgSslMode::Prefer)
                    .disable_statement_logging();
                let mut c = opts.connect().await?;
                c.execute(format!("GRANT \"{user}\" TO CURRENT_USER").as_str()).await.ok();
                c.execute(format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)").as_str()).await?;
                c.execute(format!("CREATE DATABASE \"{db}\" OWNER \"{user}\" ENCODING 'UTF8' TEMPLATE template0").as_str()).await?;
                c.execute(format!("REVOKE ALL ON DATABASE \"{db}\" FROM PUBLIC").as_str()).await?;
                let _ = c.close().await;
            }
            "mongodb" => {
                use mongodb::options::{ClientOptions, Credential, ServerAddress};
                let opts = ClientOptions::builder()
                    .hosts(vec![ServerAddress::Tcp { host: h.host.clone(), port: Some(h.port) }])
                    .credential(Credential::builder().username(h.username.clone()).password(h.password.clone()).source("admin".to_string()).build())
                    .connect_timeout(CONNECT_TIMEOUT)
                    .server_selection_timeout(CONNECT_TIMEOUT)
                    .direct_connection(true)
                    .build();
                let client = mongodb::Client::with_options(opts)?;
                // dropDatabase entfernt die Benutzer der Datenbank nicht.
                client.database(db).drop().await?;
                client.shutdown().await;
            }
            other => anyhow::bail!("unbekannte Datenbank-Art {other}"),
        }
        anyhow::Ok(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("Datenbank-Server antwortet nicht"))?
}

/// Eine inzwischen gelöschte Datenbank mit den alten Zugangsdaten neu anlegen (Wiederherstellen).
/// Gespeicherte Zugangsdaten einer Datenbank (aus einem Backup).
pub(crate) struct SavedDb<'a> {
    pub host_id: Uuid,
    pub label: &'a str,
    pub db: &'a str,
    pub user: &'a str,
    pub password_enc: &'a str,
    pub remote: &'a str,
}

pub(crate) async fn recreate(s: &AppState, server: Uuid, d: &SavedDb<'_>) -> anyhow::Result<()> {
    let SavedDb { host_id, label, db, user, password_enc, remote } = *d;
    // Wiederherstellen darf das Datenbank-Limit des Pakets nicht überschreiten.
    let Some(_busy) = creating(server) else { anyhow::bail!("Es wird gerade eine Datenbank angelegt – bitte erneut versuchen") };
    let (count, limit): (i64, i32) =
        sqlx::query_as("SELECT (SELECT count(*) FROM server_databases WHERE server_id = $1), database_limit FROM servers_all WHERE id = $1").bind(server).fetch_one(&s.db).await?;
    if count >= limit as i64 {
        anyhow::bail!("Datenbank-Limit erreicht ({limit}) – „{label}“ wurde nicht wiederhergestellt");
    }
    let (taken,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM server_databases WHERE host_id = $1 AND db_name = $2)").bind(host_id).bind(db).fetch_one(&s.db).await?;
    if taken {
        anyhow::bail!("Datenbank „{db}“ gibt es auf dem Datenbank-Server schon");
    }
    let h = load_host(s, host_id).await.map_err(|_| anyhow::anyhow!("Datenbank-Server gibt es nicht mehr"))?;
    let pw = s.secrets.decrypt(password_enc)?;
    run(&h, Op::Create { db, user, pw: &pw, remote }).await?;
    let res = sqlx::query("INSERT INTO server_databases (id, server_id, host_id, label, db_name, username, password_enc, remote) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(Uuid::now_v7())
        .bind(server)
        .bind(host_id)
        .bind(label)
        .bind(db)
        .bind(user)
        .bind(password_enc)
        .bind(remote)
        .execute(&s.db)
        .await;
    if let Err(e) = res {
        let _ = run(&h, Op::Drop { db, user, remote }).await;
        return Err(e.into());
    }
    Ok(())
}

/// Beim Löschen eines Servers: alle seine Datenbanken entfernen (soweit erreichbar).
/// Alle Datenbanken eines Servers entfernen. Fehler (Datenbank-Server nicht erreichbar) werden
/// gemeldet, damit das endgültige Löschen später wiederholt wird – die Einträge bleiben dafür
/// stehen. Ist der Datenbank-Server im Panel gar nicht mehr eingetragen, gibt es nichts zu löschen.
pub async fn drop_all(s: &AppState, server: Uuid) -> Result<(), String> {
    let mut failed = Vec::new();
    let rows: Vec<(Uuid, Uuid, String, String, String)> =
        sqlx::query_as("SELECT id, host_id, db_name, username, remote FROM server_databases WHERE server_id = $1").bind(server).fetch_all(&s.db).await.unwrap_or_default();
    for (dbid, host_id, db, username, remote) in rows {
        let res = match load_host(s, host_id).await {
            Ok(h) => run(&h, Op::Drop { db: &db, user: &username, remote: &remote }).await.map_err(|e| e.to_string()),
            Err(ApiError::NotFound) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
        match res {
            Ok(()) => {
                let _ = sqlx::query("DELETE FROM server_databases WHERE id = $1").bind(dbid).execute(&s.db).await;
            }
            Err(e) => {
                tracing::warn!(%server, database = %db, "Datenbank beim Löschen des Servers nicht entfernt: {e}");
                s.audit(None, Some(server), "database.orphaned", json!({ "database": db, "host": host_id, "error": e })).await;
                failed.push(format!("Datenbank {db}: {e}"));
            }
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers() {
        assert!(ident_ok("s1a2b3c4_luckperms") && !ident_ok("a`; DROP") && !ident_ok("A") && !ident_ok(""));
        assert!(remote_ok("%") && remote_ok("10.0.0.%") && remote_ok("2001:db8::1") && !remote_ok("x' OR 1") && !remote_ok(""));
        let pw = password();
        assert!(pw.len() >= 16 && pw.bytes().all(|b| b.is_ascii_alphanumeric()));
    }
}

#[cfg(test)]
mod tls_tests {
    use super::{internal_ok, pem_ok};

    #[test]
    fn internal_net_pattern() {
        assert!(internal_ok("10.88.0.0/255.255.0.0"));
        assert!(!internal_ok("%"));
        assert!(!internal_ok("10.88.0.0/16"));
        assert!(!internal_ok("10.88.0.0/255.255.0.0' OR 1"));
        assert!(!internal_ok("evil/255.255.0.0"));
    }

    #[test]
    fn pem_check() {
        assert!(pem_ok("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n"));
        assert!(!pem_ok("kein zertifikat"));
        assert!(!pem_ok(&format!("-----BEGIN CERTIFICATE-----{}-----END CERTIFICATE-----", "A".repeat(20_000))));
    }
}
