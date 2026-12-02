//! Schnellsuche über Server, Kunden und Nodes (Strg+K im Panel).
//!
//! Jedes Suchwort muss irgendwo vorkommen (Name, Adresse/Port, Kunde, E-Mail, Spiel, Node,
//! Bestell-/Kundennummer, ID …) – „mc 25565“ findet so den Minecraft-Server auf Port 25565.
//! Treffer im Namen und exakte Adressen stehen oben. Findet die genaue Suche nichts, sucht das
//! Panel tippfehlertolerant weiter („minecarft“ → „Minecraft“).
//!
//! Kunden sehen ausschließlich ihre eigenen Server; Kunden- und Node-Treffer nur für Admins.

use crate::{auth::CurrentUser, error::ApiResult, state::AppState};
use axum::{
    extract::{Query, State},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_QUERY: usize = 100;
const MAX_TOKENS: usize = 6;
const LIMIT: i64 = 20;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/search", get(search))
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// Suchwörter für `LIKE` vorbereiten (Platzhalter `%`/`_` und `\` maskieren).
fn like(token: &str) -> String {
    let escaped = token.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

struct Parsed {
    full: String,
    tokens: Vec<String>,
    suspended_only: bool,
}

fn parse(q: &str) -> Parsed {
    let full: String = q.trim().chars().take(MAX_QUERY).collect::<String>().to_lowercase();
    let mut suspended_only = false;
    let mut tokens = Vec::new();
    for t in full.split_whitespace() {
        match t {
            "gesperrt" | "suspended" => suspended_only = true,
            _ if tokens.len() < MAX_TOKENS => tokens.push(t.to_string()),
            _ => {}
        }
    }
    Parsed { full, tokens, suspended_only }
}

type UserHit = (Uuid, String, String, Option<String>, bool, bool, i64);
type ServerHit = (Uuid, String, bool, Option<String>, Uuid, String, String, Uuid, String, String, Option<String>, Option<String>, i32, Option<Uuid>, Option<String>);

async fn search(user: CurrentUser, State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult<Json<Value>> {
    let p = parse(&q.q);
    if p.tokens.is_empty() && !p.suspended_only {
        return Ok(Json(json!({ "servers": [], "users": [], "nodes": [], "fuzzy": false })));
    }
    let patterns: Vec<String> = p.tokens.iter().map(|t| like(t)).collect();
    let full_like = like(&p.full);
    // Score: exakter Name 100, Adresse/Port exakt 95, Name beginnt mit 80, Name enthält 60, sonst 40.
    let servers: Vec<ServerHit> = sqlx::query_as(
        "WITH c AS (
            SELECT v.id, v.name, v.suspended, v.external_id, u.id AS owner_id, u.username, u.email, n.id AS node_id, n.name AS node, n.public_ip,
                   t.name AS game, v.template_id, t.icon,
                   (SELECT a.ip || ':' || a.port FROM allocations a WHERE a.server_id = v.id AND a.is_primary LIMIT 1) AS address,
                   (SELECT string_agg(a.ip || ':' || a.port || ' ' || n.public_ip || ':' || a.port || ' ' || a.port, ' ') FROM allocations a WHERE a.server_id = v.id) AS ports,
                   lower(v.name) AS lname
            FROM servers v JOIN users u ON u.id = v.owner_id JOIN nodes n ON n.id = v.node_id LEFT JOIN templates t ON t.id = v.template_id
            WHERE v.tenant_id = $1 AND ($2 OR v.owner_id = $3 OR EXISTS (SELECT 1 FROM server_users su WHERE su.server_id = v.id AND su.user_id = $3)) AND (NOT $4 OR v.suspended)
         )
         SELECT id, name, suspended, external_id, owner_id, username, email, node_id, node, public_ip, game, address,
                CASE WHEN lname = $6 THEN 100
                     WHEN $6 <> '' AND (' ' || ports || ' ') LIKE '% ' || $6 || ' %' THEN 95
                     WHEN lname LIKE $7 ESCAPE '\\' AND left(lname, length($6)) = $6 THEN 80
                     WHEN lname LIKE $7 ESCAPE '\\' THEN 60
                     ELSE 40 END,
                template_id, icon
         FROM c
         -- Kunden/Unterbenutzer: nur Servermerkmale – nie Daten des Besitzers (sonst ließe sich dessen E-Mail erraten).
         WHERE lower(CASE WHEN $2 THEN concat_ws(' ', name, external_id, id::text, username, email, node, game, ports)
                          ELSE concat_ws(' ', name, id::text, game, ports) END) LIKE ALL($5)
         ORDER BY 13 DESC, name
         LIMIT $8",
    )
    .bind(user.tenant_id)
    .bind(user.is_admin)
    .bind(user.id)
    .bind(p.suspended_only)
    .bind(&patterns)
    .bind(p.full.replace(['%', '_', '\\'], ""))
    .bind(&full_like)
    .bind(LIMIT)
    .fetch_all(&s.db)
    .await?;

    let (mut users, mut nodes) = (Vec::new(), Vec::new());
    if user.is_admin && !p.tokens.is_empty() && !p.suspended_only {
        let rows: Vec<UserHit> = sqlx::query_as(
            "SELECT u.id, u.username, u.email, u.external_id, u.is_admin, u.disabled, (SELECT count(*) FROM servers v WHERE v.owner_id = u.id)
             FROM users u
             WHERE u.tenant_id = $1 AND lower(concat_ws(' ', u.username, u.email, u.external_id, u.id::text)) LIKE ALL($2)
             ORDER BY (lower(u.username) = $3 OR lower(u.email) = $3) DESC, u.username LIMIT 8",
        )
        .bind(user.tenant_id)
        .bind(&patterns)
        .bind(&p.full)
        .fetch_all(&s.db)
        .await?;
        users = rows
            .into_iter()
            .map(|(id, username, email, ext, admin, disabled, count)| json!({ "id": id, "username": username, "email": email, "external_id": ext, "is_admin": admin, "disabled": disabled, "servers": count }))
            .collect();
        let rows: Vec<(Uuid, String, String, bool)> = sqlx::query_as(
            "SELECT id, name, public_ip, maintenance FROM nodes WHERE tenant_id = $1 AND lower(concat_ws(' ', name, url, public_ip, id::text)) LIKE ALL($2) ORDER BY name LIMIT 5",
        )
        .bind(user.tenant_id)
        .bind(&patterns)
        .fetch_all(&s.db)
        .await?;
        nodes = rows.into_iter().map(|(id, name, ip, maint)| json!({ "id": id, "name": name, "public_ip": ip, "maintenance": maint })).collect();
    }

    let mut fuzzy = false;
    let mut servers = servers;
    if servers.is_empty() && users.is_empty() && nodes.is_empty() && p.full.chars().count() >= 3 && !p.suspended_only {
        servers = fuzzy_servers(&s, &user, &p.tokens).await?;
        fuzzy = !servers.is_empty();
    }

    // Live-Zustand aus dem (2 s) Status-Cache der Nodes – parallel, je Node eine Abfrage.
    let node_ids: HashSet<Uuid> = servers.iter().map(|r| r.7).collect();
    let states: HashMap<Uuid, String> = futures_util::future::join_all(node_ids.into_iter().map(|nid| {
        let s = s.clone();
        async move { s.node_status(nid).await }
    }))
    .await
    .into_iter()
    .flatten()
    .flat_map(|list| {
        list.iter()
            .filter_map(|v| Some((v.get("id")?.as_str()?.parse::<Uuid>().ok()?, v.get("state")?.as_str()?.to_string())))
            .collect::<Vec<_>>()
    })
    .collect();

    let servers: Vec<Value> = servers
        .into_iter()
        .map(|(id, name, suspended, ext, owner_id, username, email, _node_id, node, public_ip, game, address, _score, tpl_id, icon)| {
            // 0.0.0.0 (alle Adressen) → öffentliche IP des Nodes anzeigen.
            let display = address.as_deref().map(|a| match a.strip_prefix("0.0.0.0:") {
                Some(port) => format!("{public_ip}:{port}"),
                None => a.to_string(),
            });
            let mut v = json!({ "id": id, "name": name, "suspended": suspended, "address": display, "game": game, "state": states.get(&id), "icon": crate::routes::design::icon_value(tpl_id, icon.as_deref()) });
            if user.is_admin {
                v["external_id"] = json!(ext);
                v["owner"] = json!({ "id": owner_id, "username": username, "email": email });
                v["node"] = json!(node);
            }
            v
        })
        .collect();
    Ok(Json(json!({ "servers": servers, "users": users, "nodes": nodes, "fuzzy": fuzzy })))
}

/// Tippfehlertolerante Suche über Servernamen, Spiele und Kunden (nur wenn die genaue Suche leer bleibt).
/// Zum Vergleichen werden nur die Texte geladen; die Rechnung läuft außerhalb der Web-Worker, danach
/// werden nur die besten 10 Server vollständig geladen.
async fn fuzzy_servers(s: &AppState, user: &CurrentUser, tokens: &[String]) -> ApiResult<Vec<ServerHit>> {
    let rows: Vec<(Uuid, String, Option<String>, String, String)> = sqlx::query_as(
        "SELECT v.id, v.name, t.name, u.username, n.name
         FROM servers v JOIN users u ON u.id = v.owner_id JOIN nodes n ON n.id = v.node_id LEFT JOIN templates t ON t.id = v.template_id
         WHERE v.tenant_id = $1 AND ($2 OR v.owner_id = $3 OR EXISTS (SELECT 1 FROM server_users su WHERE su.server_id = v.id AND su.user_id = $3)) LIMIT 20000",
    )
    .bind(user.tenant_id)
    .bind(user.is_admin)
    .bind(user.id)
    .fetch_all(&s.db)
    .await?;
    let (tokens, admin) = (tokens.to_vec(), user.is_admin);
    let best: Vec<Uuid> = tokio::task::spawn_blocking(move || {
        let mut scored: Vec<(u32, String, Uuid)> = rows
            .into_iter()
            .filter_map(|(id, name, game, owner, node)| {
                let mut words: Vec<String> = Vec::new();
                for text in [Some(&name), game.as_ref(), admin.then_some(&owner), admin.then_some(&node)].into_iter().flatten() {
                    words.extend(text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string));
                }
                words.sort_unstable();
                words.dedup();
                let mut total = 0;
                for t in &tokens {
                    total += words.iter().filter_map(|w| fuzzy_word(t, w)).min()?;
                }
                Some((total, name, id))
            })
            .collect();
        scored.sort();
        scored.into_iter().take(10).map(|(_, _, id)| id).collect()
    })
    .await
    .map_err(|e| crate::error::ApiError::Internal(e.into()))?;
    if best.is_empty() {
        return Ok(Vec::new());
    }
    let mut full: Vec<ServerHit> = sqlx::query_as(
        "SELECT v.id, v.name, v.suspended, v.external_id, u.id, u.username, u.email, n.id, n.name, n.public_ip, t.name,
                (SELECT a.ip || ':' || a.port FROM allocations a WHERE a.server_id = v.id AND a.is_primary LIMIT 1), 0, v.template_id, t.icon
         FROM servers v JOIN users u ON u.id = v.owner_id JOIN nodes n ON n.id = v.node_id LEFT JOIN templates t ON t.id = v.template_id
         WHERE v.id = ANY($1)",
    )
    .bind(&best)
    .fetch_all(&s.db)
    .await?;
    full.sort_by_key(|r| best.iter().position(|id| *id == r.0));
    Ok(full)
}

/// Abstand eines Suchworts zu einem Wort (kleiner = besser), `None` = passt nicht.
/// Erlaubt: Präfix eines Wortes mit Tippfehlern (1 Fehler ab 4, 2 ab 7 Zeichen).
pub fn fuzzy_word(token: &str, word: &str) -> Option<u32> {
    let t: Vec<char> = token.chars().collect();
    let w: Vec<char> = word.chars().collect();
    let max = match t.len() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    if max == 0 {
        return word.starts_with(token).then_some(0);
    }
    if w.len() + max < t.len() {
        return None; // Wort viel kürzer als das Suchwort
    }
    // Eine Damerau-Levenshtein-Tabelle (Vertauschungen zählen 1); ihre letzte Zeile enthält den
    // Abstand zu jedem Präfix des Wortes – relevant sind Präfixe ähnlicher Länge.
    let w = &w[..w.len().min(t.len() + max)];
    let (n, m) = (t.len(), w.len());
    let cols = m + 1;
    let mut d = vec![0u32; (n + 1) * cols];
    for (j, cell) in d.iter_mut().take(cols).enumerate() {
        *cell = j as u32;
    }
    for i in 1..=n {
        d[i * cols] = i as u32;
        for j in 1..=m {
            let cost = u32::from(t[i - 1] != w[j - 1]);
            let mut v = (d[(i - 1) * cols + j] + 1).min(d[i * cols + j - 1] + 1).min(d[(i - 1) * cols + j - 1] + cost);
            if i > 1 && j > 1 && t[i - 1] == w[j - 2] && t[i - 2] == w[j - 1] {
                v = v.min(d[(i - 2) * cols + j - 2] + 1);
            }
            d[i * cols + j] = v;
        }
    }
    let best = (n.saturating_sub(max)..=m).map(|j| d[n * cols + j]).min().unwrap_or(u32::MAX);
    (best <= max as u32).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parsing_and_escaping() {
        let p = parse("  Minecraft  25565 gesperrt ");
        assert_eq!(p.tokens, vec!["minecraft", "25565"]);
        assert!(p.suspended_only);
        assert_eq!(like("50%_a\\b"), "%50\\%\\_a\\\\b%");
        assert_eq!(parse("a b c d e f g h").tokens.len(), MAX_TOKENS);
    }

    #[test]
    fn typo_tolerance() {
        assert_eq!(fuzzy_word("minecarft", "minecraft"), Some(1), "Buchstaben vertauscht");
        assert_eq!(fuzzy_word("minecraf", "minecraft"), Some(0), "Präfix");
        assert_eq!(fuzzy_word("valhiem", "valheim"), Some(1));
        assert_eq!(fuzzy_word("rsut", "rust"), Some(1));
        assert_eq!(fuzzy_word("ark", "ark"), Some(0));
        assert_eq!(fuzzy_word("arx", "ark"), None, "kurze Wörter: keine Fehler");
        assert_eq!(fuzzy_word("terraria", "minecraft"), None);
    }
}
