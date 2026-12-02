//! Kunden-Datenbanken direkt auf dem Node: Panel → Nodes → „Datenbank einrichten“.
//!
//! Der Node installiert MariaDB selbst (Installationsskript aus dem signierten Release) und
//! legt ein Verwaltungskonto an, das nur von der IP des Panels aus funktioniert. Sobald sie
//! bereit ist, trägt das Panel den Node automatisch als Datenbank-Server ein (mit `node_id`) –
//! neue Datenbanken eines Gameservers landen dann auf demselben Server wie das Spiel.

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    routes::databases::{ident_ok, internal_ok, pem_ok, test_host, Host},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

const ADMIN_USER: &str = "nexo_panel";

pub fn router() -> Router<AppState> {
    Router::new().route("/api/admin/nodes/{id}/database", get(status).post(setup))
}

/// Adresse, über die das Panel den Node erreicht (Host-Teil der Node-URL).
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next()?;
    let host = if let Some(v6) = authority.strip_prefix('[') { v6.split(']').next()? } else { authority.rsplit_once(':').map_or(authority, |(h, _)| h) };
    let ok = !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    ok.then(|| if host == "localhost" { "127.0.0.1".to_string() } else { host.to_string() })
}

/// Zugangsdaten vom Node übernehmen und als Datenbank-Server dieses Nodes eintragen bzw.
/// aktualisieren (z. B. nach erneutem Einrichten). Gibt die ID des Eintrags zurück.
///
/// `st` ist die Antwort von `/api/system/database` (darin `config` und `internal_host`).
/// Ab 0.1.16 hat die MariaDB ein eigenes Zertifikat: Das Panel verbindet sich dann nur noch
/// verschlüsselt mit geprüftem Zertifikat, und vorhandene Kunden-Konten werden umgestellt
/// (von außen nur mit TLS, Gameserver dieses Nodes über das interne Netz wie bisher).
pub async fn sync(s: &AppState, node_id: Uuid, st: &Value) -> anyhow::Result<Uuid> {
    let cfg = st.get("config").filter(|c| c.is_object()).ok_or_else(|| anyhow::anyhow!("MariaDB ist nicht eingerichtet"))?;
    let password = cfg.get("password").and_then(Value::as_str).unwrap_or_default();
    let port = cfg.get("port").and_then(Value::as_u64).unwrap_or(3306);
    anyhow::ensure!(
        cfg.get("username").and_then(Value::as_str) == Some(ADMIN_USER) && password.len() >= 32 && password.bytes().all(|b| b.is_ascii_alphanumeric()) && (1..=65535).contains(&port),
        "Ungültige Zugangsdaten vom Node"
    );
    let tls_ca = match cfg.get("tls_ca").and_then(Value::as_str).filter(|c| !c.trim().is_empty()) {
        Some(ca) if pem_ok(ca) => Some(ca.to_string()),
        Some(_) => anyhow::bail!("Ungültiges Zertifikat vom Node"),
        None => None,
    };
    let internal_host = st.get("internal_host").and_then(Value::as_str).filter(|i| internal_ok(i)).map(str::to_string);
    let (name, url, public_ip): (String, String, String) =
        sqlx::query_as("SELECT name, url, public_ip FROM nodes WHERE id = $1 AND tenant_id = $2").bind(node_id).bind(s.tenant_id).fetch_one(&s.db).await?;
    let host = url_host(&url).ok_or_else(|| anyhow::anyhow!("Node-Adresse ungültig"))?;
    // Für Kunden: die öffentliche IP des Nodes (bei einem Node auf dem Panel-Server ist die URL lokal).
    let public_host = if public_ip.is_empty() || public_ip == "0.0.0.0" { host.clone() } else { public_ip };
    let h = Host {
        engine: "mysql".into(),
        host: host.clone(),
        port: port as u16,
        username: ADMIN_USER.into(),
        password: password.into(),
        tls_ca: tls_ca.clone(),
        internal_host: internal_host.clone(),
    };

    type Existing = (Uuid, String, String, i32, Option<String>, Option<String>);
    let existing: Option<Existing> = sqlx::query_as(
        "SELECT id, host, password_enc, port, tls_ca, internal_host FROM database_hosts WHERE tenant_id = $1 AND node_id = $2 AND engine = 'mysql' AND username = $3 ORDER BY created_at LIMIT 1",
    )
    .bind(s.tenant_id)
    .bind(node_id)
    .bind(ADMIN_USER)
    .fetch_optional(&s.db)
    .await?;
    if let Some((id, old_host, enc, old_port, old_ca, old_internal)) = existing {
        let same = old_host == host && old_port == port as i32 && s.secrets.decrypt(&enc).is_ok_and(|p| p == password) && old_ca == tls_ca && old_internal == internal_host;
        if !same {
            test_host(&h).await?;
            // Erst die Kunden-Konten umstellen, dann speichern – schlägt das fehl, versucht es
            // der nächste Abruf erneut (alles darin ist wiederholbar).
            if tls_ca.is_some() && (old_ca.is_none() || old_internal != internal_host) {
                harden_accounts(s, &h, id, old_internal.as_deref()).await?;
            }
            sqlx::query("UPDATE database_hosts SET host = $3, port = $4, password_enc = $5, tls_ca = $6, internal_host = $7 WHERE id = $1 AND tenant_id = $2")
                .bind(id)
                .bind(s.tenant_id)
                .bind(&host)
                .bind(port as i32)
                .bind(s.secrets.encrypt(password)?)
                .bind(&tls_ca)
                .bind(&internal_host)
                .execute(&s.db)
                .await?;
            if tls_ca.is_some() && old_ca.is_none() {
                s.audit(None, None, "database_host.tls", json!({ "host": id, "node": node_id })).await;
                tracing::info!(node = %node_id, "MariaDB des Nodes: Verbindungen von außen jetzt nur verschlüsselt");
            }
        }
        return Ok(id);
    }
    test_host(&h).await?;
    let id = Uuid::now_v7();
    let label: String = format!("MariaDB {name}").chars().take(60).collect();
    sqlx::query(
        "INSERT INTO database_hosts (id, tenant_id, name, engine, host, port, username, password_enc, public_host, public_port, web_url, max_databases, node_id, tls_ca, internal_host)
         VALUES ($1, $2, $3, 'mysql', $4, $5, $6, $7, $8, $5, NULL, 0, $9, $10, $11)",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&label)
    .bind(&host)
    .bind(port as i32)
    .bind(ADMIN_USER)
    .bind(s.secrets.encrypt(password)?)
    .bind(&public_host)
    .bind(node_id)
    .bind(&tls_ca)
    .bind(&internal_host)
    .execute(&s.db)
    .await?;
    s.audit(None, None, "database_host.create", json!({ "host": id, "engine": "mysql", "node": node_id, "auto": true })).await;
    tracing::info!(node = %node_id, "MariaDB des Nodes als Datenbank-Server eingetragen");
    Ok(id)
}

/// Vorhandene Kunden-Konten auf TLS umstellen: `user@'%'` bekommt REQUIRE SSL, dazu ein Konto im
/// internen Netz (gleiches Passwort, gleiche Rechte), damit Gameserver auf dem Node weiterlaufen.
async fn harden_accounts(s: &AppState, h: &Host, host_id: Uuid, old_internal: Option<&str>) -> anyhow::Result<()> {
    use sqlx::{ConnectOptions, Connection, Executor};
    let dbs: Vec<(String, String, String)> =
        sqlx::query_as("SELECT db_name, username, password_enc FROM server_databases WHERE host_id = $1 AND remote = '%'").bind(host_id).fetch_all(&s.db).await?;
    let mut c = h.mysql_options().connect().await?;
    let internal = h.internal_host.as_deref().filter(|i| internal_ok(i));
    for (db, user, enc) in &dbs {
        let pw = s.secrets.decrypt(enc)?;
        // Nur vom Panel erzeugte Namen/Passwörter – trotzdem prüfen, bevor sie in SQL landen.
        anyhow::ensure!(ident_ok(db) && ident_ok(user) && pw.bytes().all(|b| b.is_ascii_alphanumeric()), "ungültiger Eintrag {user}");
        if let Some(old) = old_internal.filter(|o| internal_ok(o) && Some(*o) != internal) {
            c.execute(format!("DROP USER IF EXISTS '{user}'@'{old}'").as_str()).await?;
        }
        if let Some(net) = internal {
            c.execute(format!("CREATE USER IF NOT EXISTS '{user}'@'{net}' IDENTIFIED BY '{pw}' WITH MAX_USER_CONNECTIONS 50").as_str()).await?;
            c.execute(format!("ALTER USER '{user}'@'{net}' IDENTIFIED BY '{pw}'").as_str()).await?;
            c.execute(format!("GRANT ALL PRIVILEGES ON `{db}`.* TO '{user}'@'{net}'").as_str()).await?;
        }
        c.execute(format!("ALTER USER IF EXISTS '{user}'@'%' REQUIRE SSL").as_str()).await?;
    }
    let _ = c.close().await;
    if !dbs.is_empty() {
        tracing::info!(host = %host_id, "{} Kunden-Datenbank(en) auf TLS umgestellt", dbs.len());
    }
    Ok(())
}

/// Nach dem Beitritt eines Nodes: war MariaDB schon im Installer eingerichtet, gleich eintragen.
pub async fn sync_after_join(s: AppState, node_id: Uuid) {
    let Ok(node) = s.node(node_id).await else { return };
    let Ok(st) = node.get::<Value>("/api/system/database").await else { return };
    if st.get("config").is_some_and(Value::is_object) {
        if let Err(e) = sync(&s, node_id, &st).await {
            tracing::warn!(node = %node_id, "MariaDB des Nodes eintragen: {e:#}");
        }
    }
}

async fn status(AdminUser(_): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let node = s.node(id).await?;
    let st: Value = node.get("/api/system/database").await.map_err(|_| bad("Node unterstützt das noch nicht – bitte zuerst den Node aktualisieren"))?;
    let mut out = json!({
        "installed": st.get("installed").and_then(Value::as_bool).unwrap_or(false),
        "running": st.get("running").and_then(Value::as_bool).unwrap_or(false),
        "last_success": st.get("last_success").cloned().unwrap_or(Value::Null),
        "log": st.get("log").cloned().unwrap_or(Value::Null),
        "version": st.pointer("/config/version").cloned().unwrap_or(Value::Null),
        "tls": st.pointer("/config/tls_ca").and_then(Value::as_str).is_some_and(|c| !c.is_empty()),
        "host_id": Value::Null,
        "error": Value::Null,
    });
    // Zugangsdaten nie an den Browser – nur eintragen.
    if st.get("config").is_some_and(Value::is_object) {
        match sync(&s, id, &st).await {
            Ok(host_id) => out["host_id"] = json!(host_id),
            Err(e) => {
                let e = format!("{e:#}");
                out["error"] = json!(if e.contains("not valid for name") {
                    "Das Zertifikat der MariaDB passt nicht zur Adresse des Nodes – bitte „Erneut einrichten“ klicken (dabei wird die Adresse übernommen).".to_string()
                } else {
                    format!("MariaDB ist eingerichtet, aber das Panel kann sich nicht verbinden: {e}")
                });
            }
        }
    }
    Ok(Json(out))
}

async fn setup(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    let node = s.node(id).await?;
    // Adresse, unter der das Panel den Node erreicht – kommt ins Zertifikat der MariaDB.
    let (url,): (String,) = sqlx::query_as("SELECT url FROM nodes WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).fetch_one(&s.db).await?;
    node.post("/api/system/database", &json!({ "tls_host": url_host(&url) })).await?;
    s.audit(Some(admin.id), None, "node.database_setup", json!({ "node": id })).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

#[cfg(test)]
mod tests {
    use super::url_host;

    #[test]
    fn hosts_from_node_urls() {
        assert_eq!(url_host("https://94.1.2.3:8443").as_deref(), Some("94.1.2.3"));
        assert_eq!(url_host("https://127.0.0.1:8443/").as_deref(), Some("127.0.0.1"));
        assert_eq!(url_host("https://localhost:8443").as_deref(), Some("127.0.0.1"));
        assert_eq!(url_host("https://[2001:db8::1]:8443").as_deref(), Some("2001:db8::1"));
        assert_eq!(url_host("https://node1.example.com:8443").as_deref(), Some("node1.example.com"));
        assert_eq!(url_host("https://ev'il:8443"), None);
    }
}
