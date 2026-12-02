//! Images vorab auf die Nodes laden: Der erste Start eines Spiels auf einem Node wartet sonst
//! minutenlang auf den Download (Proton/SteamCMD-Images: 1–2 GB). Vorgeladen werden nur Images,
//! die Server dieses Hosters wirklich benutzen (Start- und Installations-Image) – nicht alle Gems,
//! sonst lägen auf jedem Node dutzende GB ungenutzter Images. Der Node lässt genau diese Liste
//! beim Aufräumen stehen.

use crate::state::AppState;
use serde_json::json;
use uuid::Uuid;

/// Images, die Server dieses Hosters benutzen (auch im Papierkorb – sie können zurückkommen).
async fn images(s: &AppState) -> Vec<String> {
    let rows: Vec<(Option<String>,)> = sqlx::query_as(
        "SELECT DISTINCT img FROM (
             SELECT v.image AS img FROM servers_all v WHERE v.tenant_id = $1
             UNION SELECT t.data #>> '{install,image}' FROM servers_all v JOIN templates t ON t.id = v.template_id WHERE v.tenant_id = $1
         ) x",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let mut list: Vec<String> = rows.into_iter().filter_map(|r| r.0).filter(|i| !i.is_empty() && i.len() <= 255).collect();
    list.sort();
    list.truncate(200);
    list
}

/// Liste an einen Node schicken (ältere Nodes kennen den Aufruf nicht – dann nichts tun).
pub async fn node(s: &AppState, node_id: Uuid) {
    // Auch eine leere Liste schicken: dann darf der Node alles Ungenutzte aufräumen.
    let list = images(s).await;
    if let Ok(n) = s.node(node_id).await {
        let _ = n.post("/api/images/prefetch", &json!({ "images": list })).await;
    }
}

/// An alle Nodes (z. B. nach dem Hinzufügen oder Aktualisieren eines Gems).
pub async fn all(s: &AppState) {
    let nodes: Vec<(Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE tenant_id = $1").bind(s.tenant_id).fetch_all(&s.db).await.unwrap_or_default();
    for (id,) in nodes {
        node(s, id).await;
    }
}

/// Im Hintergrund anstoßen, ohne die Anfrage aufzuhalten.
pub fn spawn_all(s: &AppState) {
    let s = s.clone();
    tokio::spawn(async move { all(&s).await });
}

/// Kurz nach dem Start und dann alle 6 Stunden (neue Nodes, neu gestartete Nodes).
pub async fn worker(s: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    loop {
        all(&s).await;
        tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
    }
}
