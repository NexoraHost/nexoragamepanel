//! Node-Beitritt per Einmal-Link: `install.sh node --join https://panel/…/<token>`.
//! Der Node meldet URL, Token und Zertifikats-Fingerprint; das Panel prüft die Verbindung
//! (mit Pinning) und legt den Node an. Der Link ist einmalig und 1 h gültig.

use crate::{
    auth::check_rate_limit,
    crypto::sha256_hex,
    error::{bad, ApiError, ApiResult},
    routes::admin::{register_node, NodeReq},
    state::AppState,
};
use axum::{
    extract::{ConnectInfo, Path, State},
    http::HeaderMap,
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/join/{token}", post(join))
}

async fn join(State(s): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(token): Path<String>, Json(mut req): Json<NodeReq>) -> ApiResult<Json<Value>> {
    check_rate_limit(&s, &format!("join-ip:{}", crate::auth::client_ip(&addr, &headers)))?;
    // Token atomar entwerten – kann nur einmal verwendet werden.
    let row: Option<(Option<Uuid>,)> = sqlx::query_as(
        "UPDATE node_join_tokens SET used_at = now() WHERE token_hash = $1 AND tenant_id = $2 AND used_at IS NULL AND expires_at > now() RETURNING created_by",
    )
    .bind(sha256_hex(&token))
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    let (created_by,) = row.ok_or_else(|| ApiError::BadRequest("Beitrittslink ungültig, bereits benutzt oder abgelaufen – im Panel einen neuen erzeugen".into()))?;
    if !req.url.starts_with("https://") {
        return Err(bad("Node muss per HTTPS erreichbar sein"));
    }
    // Eindeutigen Namen wählen (z. B. Hostname, bei Bedarf mit Zähler).
    let base: String = req.name.trim().chars().filter(|c| c.is_ascii_alphanumeric() || "-_. ".contains(*c)).take(48).collect();
    let base = if base.is_empty() { "Node".to_string() } else { base };
    let mut name = base.clone();
    for n in 2..100 {
        let (exists,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM nodes WHERE tenant_id = $1 AND lower(name) = lower($2))").bind(s.tenant_id).bind(&name).fetch_one(&s.db).await?;
        if !exists {
            break;
        }
        name = format!("{base}-{n}");
    }
    req.name = name.clone();
    let result = register_node(&s, created_by, req).await;
    match result {
        Ok((id, _)) => {
            sqlx::query("UPDATE node_join_tokens SET node_id = $1 WHERE token_hash = $2").bind(id).bind(sha256_hex(&token)).execute(&s.db).await?;
            // MariaDB schon im Installer eingerichtet? Dann gleich als Datenbank-Server eintragen.
            tokio::spawn(crate::routes::nodedb::sync_after_join(s.clone(), id));
            // Images der Gems schon mal laden – der erste Spielstart geht dann sofort los.
            let s2 = s.clone();
            tokio::spawn(async move { crate::prefetch::node(&s2, id).await });
            Ok(Json(json!({ "node_id": id, "name": name })))
        }
        Err(e) => {
            // Fehlgeschlagen (z. B. Node nicht erreichbar): Link wieder freigeben.
            sqlx::query("UPDATE node_join_tokens SET used_at = NULL WHERE token_hash = $1").bind(sha256_hex(&token)).execute(&s.db).await?;
            Err(e)
        }
    }
}
