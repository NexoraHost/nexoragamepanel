//! Spieler-Verwaltung für Minecraft: online, Whitelist, OPs, Banns.
//! Läuft der Server, gehen Änderungen als Konsolenbefehl hinaus (wirken sofort);
//! sonst werden die JSON-Dateien direkt bearbeitet (UUID von Mojang bzw. offline berechnet).

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    routes::servers::{access, ServerRow},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    routing::get,
    Json, Router,
};
use md5::{Digest, Md5};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/servers/{id}/players", get(overview).post(action))
}

const FILES: &[(&str, &str)] = &[("whitelist", "whitelist.json"), ("ops", "ops.json"), ("banned", "banned-players.json"), ("banned_ips", "banned-ips.json")];

async fn is_minecraft(s: &AppState, row: &ServerRow) -> ApiResult<bool> {
    let Some(tid) = row.template_id else { return Ok(false) };
    let d: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?;
    let t: Option<Template> = d.and_then(|(d,)| serde_json::from_value(d).ok());
    Ok(t.and_then(|t| t.sleep_query()).is_some_and(|(q, _)| q == "minecraft"))
}

async fn read_json(s: &AppState, row: &ServerRow, file: &str) -> Value {
    match s.node(row.node_id).await {
        Ok(n) => match tokio::time::timeout(std::time::Duration::from_secs(10), n.get_bytes(&format!("/api/servers/{}/files/contents?path={file}", row.id))).await {
            Ok(Ok(b)) => serde_json::from_slice(&b).unwrap_or(json!([])),
            _ => json!([]),
        },
        Err(_) => json!([]),
    }
}

/// Wert aus server.properties (None = Datei/Schlüssel fehlt).
async fn property(s: &AppState, row: &ServerRow, key: &str) -> Option<String> {
    let n = s.node(row.node_id).await.ok()?;
    let b = n.get_bytes(&format!("/api/servers/{}/files/contents?path=server.properties", row.id)).await.ok()?;
    String::from_utf8_lossy(&b).lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

async fn online_mode(s: &AppState, row: &ServerRow) -> bool {
    property(s, row, "online-mode").await.as_deref() != Some("false")
}

async fn overview(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = access(&s, &user, id).await?.require("console")?;
    if !is_minecraft(&s, &row).await? {
        return Ok(Json(json!({ "supported": false })));
    }
    // Alles gleichzeitig abfragen (Status, server.properties einmal, vier Listen), mit kurzem Zeitlimit.
    let query = format!("/api/servers/{id}/query");
    let props = async {
        let n = s.node(row.node_id).await.ok()?;
        let b = tokio::time::timeout(std::time::Duration::from_secs(10), n.get_bytes(&format!("/api/servers/{id}/files/contents?path=server.properties"))).await.ok()?.ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    };
    let (live, props, lists) = tokio::join!(
        s.node_quick::<Value>(row.node_id, &query),
        props,
        futures_util::future::join_all(FILES.iter().map(|(_, f)| read_json(&s, &row, f)))
    );
    let prop = |key: &str| {
        props.as_deref().and_then(|p| {
            p.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == key).then(|| v.trim().to_string())
            })
        })
    };
    let mut out = json!({
        "supported": true, "live": live.unwrap_or(json!({ "online": false })), "online_mode": prop("online-mode").as_deref() != Some("false"),
        "whitelist_enabled": prop("white-list").as_deref() == Some("true"),
    });
    for ((k, _), v) in FILES.iter().zip(lists) {
        out[*k] = v;
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ActionReq {
    /// whitelist_add | whitelist_remove | op | deop | ban | pardon | kick | ban_ip | pardon_ip | whitelist_on | whitelist_off
    action: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    reason: String,
}

fn valid_name(n: &str) -> bool {
    (1..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// UUID wie im Offline-Modus von Minecraft: MD5("OfflinePlayer:" + Name) als Version 3.
pub fn offline_uuid(name: &str) -> String {
    let mut h: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    Uuid::from_bytes(h).hyphenated().to_string()
}

async fn mojang_uuid(name: &str) -> ApiResult<(String, String)> {
    let resp = reqwest::Client::new()
        .get(format!("https://api.mojang.com/users/profiles/minecraft/{name}"))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| ApiError::Node(format!("Mojang nicht erreichbar: {e}")))?;
    if !resp.status().is_success() || resp.status().as_u16() == 204 {
        return Err(bad("Diesen Minecraft-Account gibt es nicht"));
    }
    let v: Value = resp.json().await.map_err(|e| ApiError::Node(e.to_string()))?;
    let raw = v["id"].as_str().ok_or_else(|| bad("Diesen Minecraft-Account gibt es nicht"))?;
    let uuid = Uuid::parse_str(raw).map_err(|_| bad("Mojang lieferte keine gültige UUID"))?.hyphenated().to_string();
    Ok((uuid, v["name"].as_str().unwrap_or(name).to_string()))
}

async fn action(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<ActionReq>) -> ApiResult<Json<Value>> {
    let row = access(&s, &user, id).await?.require("console")?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    if !is_minecraft(&s, &row).await? {
        return Err(bad("Spieler-Verwaltung gibt es nur für Minecraft"));
    }
    let ip_action = matches!(r.action.as_str(), "ban_ip" | "pardon_ip");
    let toggle = matches!(r.action.as_str(), "whitelist_on" | "whitelist_off");
    if ip_action {
        r.name.parse::<std::net::IpAddr>().map_err(|_| bad("Bitte eine gültige IP-Adresse angeben"))?;
    } else if !toggle && !valid_name(&r.name) {
        return Err(bad("Spielername: 1–16 Zeichen, Buchstaben, Zahlen und _"));
    }
    let reason: String = r.reason.chars().filter(|c| !c.is_control()).take(100).collect();
    let cmd = match r.action.as_str() {
        "whitelist_add" => format!("whitelist add {}", r.name),
        "whitelist_remove" => format!("whitelist remove {}", r.name),
        "op" => format!("op {}", r.name),
        "deop" => format!("deop {}", r.name),
        "ban" => format!("ban {} {}", r.name, reason).trim().to_string(),
        "pardon" => format!("pardon {}", r.name),
        "kick" => format!("kick {} {}", r.name, reason).trim().to_string(),
        "ban_ip" => format!("ban-ip {}", r.name),
        "pardon_ip" => format!("pardon-ip {}", r.name),
        "whitelist_on" => "whitelist on".into(),
        "whitelist_off" => "whitelist off".into(),
        _ => return Err(bad("Unbekannte Aktion")),
    };
    let node = s.node(row.node_id).await?;
    let live: Value = node.get(&format!("/api/servers/{id}")).await?;
    if live["state"] == "running" {
        node.post(&format!("/api/servers/{id}/command"), &json!({ "command": cmd })).await?;
        s.audit(Some(user.id), Some(id), "players.command", json!({ "action": r.action, "name": r.name })).await;
        return Ok(Json(json!({ "applied": "command" })));
    }
    // Server aus: Dateien bearbeiten.
    if r.action == "kick" {
        return Err(bad("Der Server läuft nicht – niemand zum Rauswerfen"));
    }
    if toggle {
        let b = node.get_bytes(&format!("/api/servers/{id}/files/contents?path=server.properties")).await.unwrap_or_default();
        let text = String::from_utf8_lossy(&b);
        let val = if r.action == "whitelist_on" { "true" } else { "false" };
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        match lines.iter_mut().find(|l| l.trim_start().starts_with("white-list=")) {
            Some(l) => *l = format!("white-list={val}"),
            None => lines.push(format!("white-list={val}")),
        }
        node.put_bytes(&format!("/api/servers/{id}/files/contents?path=server.properties"), (lines.join("\n") + "\n").into_bytes()).await?;
        return Ok(Json(json!({ "applied": "file" })));
    }
    let (file, key) = match r.action.as_str() {
        "whitelist_add" | "whitelist_remove" => ("whitelist.json", "name"),
        "op" | "deop" => ("ops.json", "name"),
        "ban" | "pardon" => ("banned-players.json", "name"),
        _ => ("banned-ips.json", "ip"),
    };
    let mut list: Vec<Value> = read_json(&s, &row, file).await.as_array().cloned().unwrap_or_default();
    let same = |e: &Value| e[key].as_str().is_some_and(|v| v.eq_ignore_ascii_case(&r.name));
    let adding = matches!(r.action.as_str(), "whitelist_add" | "op" | "ban" | "ban_ip");
    list.retain(|e| !same(e));
    if adding {
        let created = chrono::Local::now().format("%Y-%m-%d %H:%M:%S %z").to_string();
        let entry = if ip_action {
            json!({ "ip": r.name, "created": created, "source": "Server", "expires": "forever", "reason": if reason.is_empty() { "Banned by an operator." } else { reason.as_str() } })
        } else {
            let (uuid, name) = if online_mode(&s, &row).await { mojang_uuid(&r.name).await? } else { (offline_uuid(&r.name), r.name.clone()) };
            match r.action.as_str() {
                "op" => json!({ "uuid": uuid, "name": name, "level": 4, "bypassesPlayerLimit": false }),
                "ban" => json!({ "uuid": uuid, "name": name, "created": created, "source": "Server", "expires": "forever", "reason": if reason.is_empty() { "Banned by an operator." } else { reason.as_str() } }),
                _ => json!({ "uuid": uuid, "name": name }),
            }
        };
        list.push(entry);
    }
    node.put_bytes(&format!("/api/servers/{id}/files/contents?path={file}"), serde_json::to_vec_pretty(&list).map_err(anyhow::Error::from)?).await?;
    s.audit(Some(user.id), Some(id), "players.file", json!({ "action": r.action, "name": r.name })).await;
    Ok(Json(json!({ "applied": "file" })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_minecraft() {
        // Bekannter Wert: OfflinePlayer:Notch
        assert_eq!(offline_uuid("Notch"), "b50ad385-829d-3141-a216-7e7d7539ba7f");
        assert!(valid_name("Steve_01") && !valid_name("a b") && !valid_name("x; stop") && !valid_name(""));
    }
}
