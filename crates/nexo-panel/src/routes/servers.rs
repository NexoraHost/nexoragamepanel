//! Server-Ansicht für Kunden (Besitzer) und Admins: Status, Power, Konsole, Dateien.

use crate::{
    auth::{user_from_headers, CurrentUser},
    error::{bad, ApiError, ApiResult},
    routes::validate_variables,
    state::AppState,
};
use axum::{
    body::Bytes,
    extract::{
        ws::{Message as AxMsg, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{future::join_all, SinkExt, StreamExt};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use tokio_tungstenite::tungstenite::Message as TMsg;
use uuid::Uuid;

const MAX_UPLOAD: usize = 16 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers", get(list))
        .route("/api/servers/{id}", get(detail))
        .route("/api/servers/{id}/power", post(power))
        .route("/api/servers/{id}/command", post(command))
        .route("/api/servers/{id}/reinstall", post(reinstall))
        .route("/api/servers/{id}/variables", axum::routing::put(update_variables))
        .route("/api/servers/{id}/auto-update", axum::routing::put(set_auto_update))
        .route("/api/servers/{id}/image", axum::routing::put(set_image))
        .route("/api/servers/{id}/compat", get(compat_preview))
        .route("/api/servers/{id}/version", post(change_version))
        .route("/api/servers/{id}/ws", get(websocket))
        .route("/api/servers/{id}/desktop", get(desktop_info))
        .route("/api/servers/{id}/desktop/ws", get(desktop_ws))
        .route("/api/servers/{id}/activity", get(activity))
        .route("/api/servers/{id}/console-ticket", post(console_ticket))
        .route("/api/servers/{id}/sftp-password", post(sftp_password))
        .route("/api/servers/{id}/files/list", get(files_list))
        .route("/api/servers/{id}/files/contents", get(files_read).put(files_write))
        .route("/api/servers/{id}/files/delete", post(files_post))
        .route("/api/servers/{id}/files/mkdir", post(files_post))
        .route("/api/servers/{id}/files/rename", post(files_post))
        .route("/api/servers/{id}/files/compress", post(files_archive))
        .route("/api/servers/{id}/files/decompress", post(files_archive))
}

#[derive(sqlx::FromRow, Clone)]
pub struct ServerRow {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub node_id: Uuid,
    pub template_id: Option<Uuid>,
    pub name: String,
    pub description: String,
    pub image: String,
    pub env: Value,
    pub memory_mb: i64,
    pub cpu_percent: i32,
    pub disk_mb: i64,
    pub suspended: bool,
    pub backup_limit: i32,
    /// Gesamtgröße aller Backups in MB (0 = unbegrenzt)
    pub backup_size_mb: i64,
    pub database_limit: i32,
}

pub const SERVER_COLS: &str = "id, owner_id, node_id, template_id, name, description, image, env, memory_mb, cpu_percent, disk_mb, suspended, backup_limit, database_limit, backup_size_mb";

/// Rechte, die Unterbenutzer bekommen können (Besitzer und Admins haben immer alle).
pub const PERMISSIONS: &[&str] = &["console", "power", "files", "backups", "schedules", "databases", "settings"];

/// Zugriff eines Benutzers auf einen Server: voll (Besitzer/Admin) oder als Unterbenutzer mit Rechten.
pub struct Access {
    pub row: ServerRow,
    /// Besitzer oder Admin
    pub full: bool,
    pub perms: Vec<String>,
}

impl Access {
    pub fn can(&self, perm: &str) -> bool {
        self.full || self.perms.iter().any(|p| p == perm)
    }

    pub fn permissions(&self) -> Vec<&'static str> {
        PERMISSIONS.iter().copied().filter(|p| self.can(p)).collect()
    }

    pub fn require(self, perm: &str) -> ApiResult<ServerRow> {
        if self.can(perm) {
            Ok(self.row)
        } else {
            Err(ApiError::Denied("Dafür hast du auf diesem Server keine Berechtigung".into()))
        }
    }
}


/// Lädt einen Server mit den Rechten des Benutzers. Ohne Beziehung zum Server: 404 (keine Existenz verraten).
pub async fn access(s: &AppState, user: &CurrentUser, id: Uuid) -> ApiResult<Access> {
    let row: Option<ServerRow> = sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers WHERE id = $1 AND tenant_id = $2"))
        .bind(id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let row = row.ok_or(ApiError::NotFound)?;
    if row.owner_id == user.id || user.is_admin {
        return Ok(Access { row, full: true, perms: vec![] });
    }
    let perms: Option<(Vec<String>,)> =
        sqlx::query_as("SELECT permissions FROM server_users WHERE server_id = $1 AND user_id = $2").bind(id).bind(user.id).fetch_optional(&s.db).await?;
    let (perms,) = perms.ok_or(ApiError::NotFound)?;
    Ok(Access { row, full: false, perms })
}

/// Server laden, wenn der Benutzer Besitzer/Admin ist oder als Unterbenutzer dieses Recht hat.
pub async fn load_perm(s: &AppState, user: &CurrentUser, id: Uuid, perm: &str) -> ApiResult<ServerRow> {
    access(s, user, id).await?.require(perm)
}

/// Nur Besitzer oder Admin (z. B. Unterbenutzer verwalten, SFTP-Passwort des Servers).
pub async fn load(s: &AppState, user: &CurrentUser, id: Uuid) -> ApiResult<ServerRow> {
    let a = access(s, user, id).await?;
    if !a.full {
        return Err(ApiError::Denied("Das darf nur der Besitzer des Servers".into()));
    }
    Ok(a.row)
}

/// Automatisches Backup vor Neuinstallation/Versionswechsel reservieren (der Node erstellt es
/// direkt vor der Installation). Ohne Backups im Paket oder bei Fehler: ohne Backup weiter.
async fn auto_backup(s: &AppState, row: &ServerRow, name: &str, user: Uuid) -> Option<Uuid> {
    if row.backup_limit <= 0 {
        return None;
    }
    match crate::routes::backups::reserve(s, row, name, true, Some(user), &[]).await {
        Ok(bid) => Some(bid),
        Err(e) => {
            tracing::info!(server = %row.id, "kein automatisches Backup: {e}");
            None
        }
    }
}

fn not_suspended(row: &ServerRow) -> ApiResult<()> {
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    Ok(())
}

async fn addresses(s: &AppState, id: Uuid, template: Option<&Template>) -> ApiResult<Vec<Value>> {
    // Nur Ports auf dem aktuellen Node (während eines Umzugs sind auf dem Ziel schon welche reserviert).
    let rows: Vec<(String, i32, bool, Option<String>)> = sqlx::query_as(
        "SELECT a.ip, a.port, a.is_primary, a.var FROM allocations a JOIN servers v ON v.id = a.server_id AND v.node_id = a.node_id WHERE a.server_id = $1 ORDER BY a.is_primary DESC, a.var IS NULL, a.port",
    )
        .bind(id)
        .fetch_all(&s.db)
        .await?;
    // Bezeichnung der Spiel-Ports aus dem Gem (z. B. „Query-Port“), damit der Kunde weiß, wofür welcher Port ist.
    Ok(rows
        .into_iter()
        .map(|(ip, port, primary, var)| {
            let (kind, label) = match (&var, primary) {
                (_, true) => ("game", "Spielport".to_string()),
                (Some(v), _) => ("game_extra", template.and_then(|t| t.variables.iter().find(|x| &x.env == v)).map(|x| x.name.clone()).unwrap_or_else(|| v.clone())),
                (None, _) => ("extra", "Zusatzport".to_string()),
            };
            json!({"ip": ip, "port": port, "primary": primary, "kind": kind, "label": label})
        })
        .collect())
}

type ListRow = (Uuid, String, String, bool, Uuid, i64, i32, i64, Option<String>, Option<i32>, String, Option<String>, Option<Uuid>, Option<String>, bool, Option<Uuid>);

async fn list(user: CurrentUser, State(s): State<AppState>) -> ApiResult<Json<Vec<Value>>> {
    // Eine Abfrage für alles (statt zwei Abfragen pro Server).
    let rows: Vec<ListRow> = sqlx::query_as(
        "SELECT v.id, v.name, v.description, v.suspended, v.node_id, v.memory_mb, v.cpu_percent, v.disk_mb,
                a.ip, a.port, n.public_ip, t.name, t.id, t.icon, v.owner_id <> $2, v.parent_id
         FROM servers v
         JOIN nodes n ON n.id = v.node_id
         LEFT JOIN allocations a ON a.server_id = v.id AND a.is_primary
         LEFT JOIN templates t ON t.id = v.template_id
         WHERE v.tenant_id = $1 AND (v.owner_id = $2 OR EXISTS (SELECT 1 FROM server_users su WHERE su.server_id = v.id AND su.user_id = $2))
         ORDER BY v.owner_id <> $2, v.name",
    )
    .bind(s.tenant_id)
    .bind(user.id)
    .fetch_all(&s.db)
    .await?;
    // Live-Zustand: ein schlanker Aufruf pro Node, parallel und kurz zwischengespeichert.
    let mut nodes: Vec<Uuid> = rows.iter().map(|r| r.4).collect();
    nodes.sort();
    nodes.dedup();
    let lists = join_all(nodes.into_iter().map(|nid| {
        let s = s.clone();
        async move { s.node_status(nid).await }
    }))
    .await;
    let live: HashMap<Uuid, &Value> =
        lists.iter().flatten().flat_map(|l| l.iter()).filter_map(|v| Some((v.get("id")?.as_str()?.parse().ok()?, v))).collect();

    Ok(Json(
        rows.into_iter()
            .map(|(id, name, description, suspended, _node, memory_mb, cpu_percent, disk_mb, ip, port, node_ip, template, tpl_id, icon, shared, parent_id)| {
                let l = live.get(&id);
                json!({
                    "id": id, "name": name, "description": description, "suspended": suspended, "shared": shared, "parent_id": parent_id,
                    "address": ip.zip(port).map(|(ip, port)| format!("{ip}:{port}")), "node_public_ip": node_ip,
                    "limits": {"memory_mb": memory_mb, "cpu_percent": cpu_percent, "disk_mb": disk_mb},
                    "state": l.and_then(|l| l.get("state")).cloned().unwrap_or(json!("unknown")),
                    "sleeping": l.and_then(|l| l.get("sleeping")).cloned().unwrap_or(json!(false)),
                    "installed": l.and_then(|l| l.get("installed")).cloned(),
                    "stats": l.and_then(|l| l.get("stats")).cloned(),
                    "template": template,
                    "template_icon": crate::routes::design::icon_value(tpl_id, icon.as_deref()),
                })
            })
            .collect(),
    ))
}

/// IPv6-Adresse eines Nodes für Spieler (wenn dort eingeschaltet), 5 Minuten gemerkt – nicht bei
/// jedem Seitenaufruf die Node fragen.
static IPV6_CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<Uuid, (std::time::Instant, Option<Value>)>>> = std::sync::LazyLock::new(Default::default);

/// Nach Änderung der IPv6-Einstellung eines Nodes sofort neu abfragen.
pub(crate) fn forget_ipv6(node_id: Uuid) {
    IPV6_CACHE.lock().unwrap().remove(&node_id);
}

async fn node_ipv6(s: &AppState, node_id: Uuid) -> Option<Value> {
    const CACHE: &std::sync::LazyLock<std::sync::Mutex<HashMap<Uuid, (std::time::Instant, Option<Value>)>>> = &IPV6_CACHE;
    if let Some((at, v)) = CACHE.lock().unwrap().get(&node_id) {
        if at.elapsed() < std::time::Duration::from_secs(300) {
            return v.clone();
        }
    }
    let sys: Value = s.node_quick(node_id, "/api/system").await.ok()?;
    let v6 = sys.get("ipv6").and_then(|v6| v6.get("enabled")?.as_bool()?.then(|| v6.get("addresses").and_then(|a| a.get(0)).cloned()).flatten());
    let mut cache = CACHE.lock().unwrap();
    cache.retain(|_, (at, _)| at.elapsed() < std::time::Duration::from_secs(300));
    cache.insert(node_id, (std::time::Instant::now(), v6.clone()));
    v6
}

pub(crate) async fn template_of(s: &AppState, row: &ServerRow) -> ApiResult<Option<Template>> {
    let Some(tid) = row.template_id else { return Ok(None) };
    let data: Option<(Value,)> = sqlx::query_as("SELECT data FROM templates WHERE id = $1").bind(tid).fetch_optional(&s.db).await?;
    Ok(data.and_then(|(d,)| serde_json::from_value(d).ok()))
}

async fn detail(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let acc = access(&s, &user, id).await?;
    let (perms, role) = (acc.permissions(), if acc.row.owner_id == user.id { "owner" } else if acc.full { "admin" } else { "subuser" });
    // Startvariablen enthalten oft Passwörter (RCON …) – nur mit Recht „Einstellungen“.
    let see_variables = acc.can("settings");
    let row = acc.row;
    let live_path = format!("/api/servers/{id}");
    // Gem, Symbol, Node-Adresse und Aufteilen-Angaben in einer Abfrage; das Gem wird nur einmal gelesen.
    type Extra = (Option<Value>, Option<String>, String, Option<Uuid>, i32, Option<String>);
    let extra = sqlx::query_as::<_, Extra>(
        "SELECT t.data, t.icon, n.public_ip, v.parent_id, v.split_limit, p.name
         FROM servers v JOIN nodes n ON n.id = v.node_id LEFT JOIN templates t ON t.id = v.template_id LEFT JOIN servers p ON p.id = v.parent_id
         WHERE v.id = $1",
    )
    .bind(id)
    .fetch_one(&s.db);
    let (live, ipv6, extra) = tokio::join!(s.node_quick::<Value>(row.node_id, &live_path), node_ipv6(&s, row.node_id), extra);
    let (tpl_data, icon, node_public_ip, parent_id, split_limit, parent_name) = extra?;
    let tpl: Option<Template> = tpl_data.and_then(|d| serde_json::from_value(d).ok());
    let live: Option<Value> = match live {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!(server = %id, "Node-Status: {e}");
            None
        }
    };
    // Wählbare Images (z. B. Java-Versionen) und was zur eingestellten Spielversion passt.
    let versions = tpl.as_ref().map(|t| {
        let images: Vec<Value> = t.images.iter().map(|i| json!({ "label": i.label, "image": i.image })).collect();
        let compat = t.effective_compat().and_then(|c| t.check_compat(&current_value(t, &row.env, &c.variable)));
        (images, compat.map(|c| json!(c)))
    });
    let template_icon = row.template_id.and_then(|tid| crate::routes::design::icon_value(Some(tid), icon.as_deref()));
    let env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    let variables: Vec<Value> = tpl
        .as_ref()
        .filter(|_| see_variables)
        .map(|t| {
            let ports: Vec<&str> = t.port_vars().iter().map(|v| v.env.as_str()).collect();
            t.variables
                .iter()
                .filter(|v| v.customer_viewable() || user.is_admin)
                .map(|v| {
                    let value = env.get(&v.env).cloned().unwrap_or_else(|| v.default.clone());
                    // Konto-Zugangsdaten: nur „hinterlegt“, nie der Wert selbst.
                    let (value, secret_set) = if v.write_only() { (String::new(), !value.trim().is_empty()) } else { (value, false) };
                    json!({
                        "secret": v.write_only(), "secret_set": secret_set,
                        "port": ports.contains(&v.env.as_str()),
                        "name": v.name, "description": v.description, "env": v.env, "rules": v.rules,
                        "editable": v.customer_editable() || user.is_admin,
                        "license": v.license, "license_url": v.license_url, "license_install": v.license_install,
                        "value": value,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let auto_internal = auto_update_setting(&s, id).await?;
    let updates = tpl.as_ref().map(|t| update_info(t, &row.env, auto_internal));
    // Lizenz-Variablen ohne Wert: Server startet erst, wenn der Kunde sie einträgt.
    let license_missing: Vec<&str> = tpl.as_ref().map(|t| t.missing_licenses(&env).into_iter().map(|v| v.env.as_str()).collect()).unwrap_or_default();
    let sleeping = live.as_ref().and_then(|l| l.get("sleeping")).and_then(Value::as_bool).unwrap_or(false);
    let sleep = crate::routes::sleep::info(&s, &row, tpl.as_ref(), sleeping).await?;
    // Aufteilen: Tab nur für Besitzer/Admin, wenn freigeschaltet oder schon Unterserver bestehen.
    let split = if role == "subuser" {
        Value::Null
    } else {
        let kids = crate::routes::split::children_count(&s, id).await?;
        json!({ "parent": parent_id.zip(parent_name).map(|(pid, name)| json!({ "id": pid, "name": name })), "limit": split_limit, "children": kids })
    };
    Ok(Json(json!({
        "role": role, "permissions": perms, "sleep": sleep, "license_missing": license_missing, "split": split,
        "desktop": tpl.as_ref().is_some_and(has_desktop),
        "minecraft": tpl.as_ref().and_then(|t| t.sleep_query()).is_some_and(|(q, _)| q == "minecraft"),
        "limits_extra": { "backups": row.backup_limit, "databases": row.database_limit, "backup_size_mb": row.backup_size_mb },
        "updates": { "supported": updates.is_some_and(|u| u.0), "auto": updates.is_some_and(|u| u.1) },
        "id": row.id, "name": row.name, "description": row.description, "image": row.image,
        "suspended": row.suspended,
        "limits": {"memory_mb": row.memory_mb, "cpu_percent": row.cpu_percent, "disk_mb": row.disk_mb},
        "addresses": addresses(&s, id, tpl.as_ref()).await?,
        "node_public_ip": node_public_ip,
        "sftp": {
            "host": node_public_ip,
            "port": 2022,
            "username": crate::routes::remote::sftp_username(&user.username, row.id),
            // Admins melden sich aus Sicherheitsgründen nie mit dem Panel-Passwort per SFTP an.
            "panel_password": !user.is_admin,
        },
        "variables": variables,
        "state": live.as_ref().and_then(|l| l.get("state")).cloned().unwrap_or(json!("unknown")),
        "installed": live.as_ref().and_then(|l| l.get("installed")).cloned(),
        "install_waiting": live.as_ref().and_then(|l| l.get("install_waiting")).and_then(Value::as_bool).unwrap_or(false),
        "stats": live.as_ref().and_then(|l| l.get("stats")).cloned(),
        "template": live.as_ref().and_then(|l| l.get("template")).cloned(),
        "template_icon": template_icon,
        "images": versions.as_ref().map(|v| v.0.clone()),
        "compat": versions.as_ref().and_then(|v| v.1.clone()),
        "disk": live.as_ref().and_then(|l| l.get("disk")).cloned(),
        "node_ipv6": ipv6,
        "node_online": live.is_some(),
    })))
}

#[derive(Deserialize)]
struct ActivityQuery {
    /// Nur Einträge vor diesem Zeitpunkt (zum Weiterblättern).
    before: Option<chrono::DateTime<chrono::Utc>>,
    action: Option<String>,
}

/// Aktivitätsprotokoll des Servers (nur Besitzer/Admin): wer hat wann gestartet, Dateien geändert,
/// Backups eingespielt … Administratoren erscheinen als „Support“, IP-Adressen werden nicht gezeigt.
async fn activity(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<ActivityQuery>) -> ApiResult<Json<Value>> {
    load(&s, &user, id).await?;
    type Row = (i64, chrono::DateTime<chrono::Utc>, String, Value, Option<String>, Option<bool>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT l.id, l.created_at, l.action, l.details, u.username, u.is_admin FROM audit_log l LEFT JOIN users u ON u.id = l.user_id
         WHERE l.server_id = $1 AND l.tenant_id = $2 AND ($3::timestamptz IS NULL OR l.created_at < $3)
           AND ($4::text IS NULL OR l.action LIKE $4 || '%') AND l.action NOT IN ('server.create', 'database.orphaned')
         ORDER BY l.created_at DESC LIMIT 50",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(q.before)
    .bind(q.action.as_deref().filter(|a| a.len() <= 40 && a.bytes().all(|b| b.is_ascii_lowercase() || b == b'.' || b == b'_')))
    .fetch_all(&s.db)
    .await?;
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|(eid, at, action, mut details, username, admin)| {
            if let Some(o) = details.as_object_mut() {
                o.remove("ip");
            }
            let who = match (username, admin) {
                (_, Some(true)) => "Support".to_string(),
                (Some(u), _) if u.starts_with("api:") => "Shop/API".to_string(),
                (Some(u), _) => u,
                (None, _) => "System".to_string(),
            };
            json!({ "id": eid, "at": at, "action": action, "user": who, "details": details })
        })
        .collect();
    Ok(Json(json!({ "entries": entries })))
}

#[derive(Deserialize)]
struct PowerReq {
    action: String,
}

async fn power(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<PowerReq>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "power").await?;
    if !matches!(req.action.as_str(), "start" | "stop" | "restart" | "kill" | "update") {
        return Err(bad("unbekannte Aktion"));
    }
    if req.action == "update" {
        let template = template_of(&s, &row).await?;
        if !template.as_ref().is_some_and(|t| t.updates_supported()) {
            return Err(bad("Dieses Gem hat kein Update beim Start – „Neu installieren“ lädt die neuesten Spieldateien"));
        }
    }
    if req.action != "stop" && req.action != "kill" {
        not_suspended(&row)?;
        if let Some(t) = template_of(&s, &row).await? {
            let env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
            if let Some(v) = t.missing_licenses(&env).first() {
                return Err(ApiError::Conflict(format!("Bitte zuerst „{}“ eintragen – ohne startet der Server nicht", v.name)));
            }
        }
        if crate::jobs::running(&s, "dbrestore", Some(id)).await {
            return Err(ApiError::Conflict("Datenbanken werden gerade wiederhergestellt – bitte warten, bis das fertig ist".into()));
        }
        // Zusatzports (Query, RCON, Reliable …) vor dem Start eigene, weitergeleitete Ports geben.
        crate::routes::ports::assign_port_vars(&s, id).await?;
    }
    s.node(row.node_id).await?.post(&format!("/api/servers/{id}/power"), &json!({"action": req.action})).await?;
    s.audit(Some(user.id), Some(id), &format!("server.power.{}", req.action), json!({})).await;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct CommandReq {
    command: String,
}

async fn command(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<CommandReq>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "console").await?;
    not_suspended(&row)?;
    s.node(row.node_id).await?.post(&format!("/api/servers/{id}/command"), &json!({"command": req.command})).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reinstall(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "settings").await?;
    not_suspended(&row)?;
    install_licenses_present(&s, &row).await?;
    // Vorher automatisch sichern (wenn das Paket Backups enthält) – Neuinstallationen können Dateien überschreiben.
    let backup = auto_backup(&s, &row, "Vor Neuinstallation", user.id).await;
    s.node(row.node_id).await?.post(&format!("/api/servers/{id}/install"), &json!({ "backup_id": backup })).await?;
    s.audit(Some(user.id), Some(id), "server.reinstall", json!({})).await;
    Ok(StatusCode::ACCEPTED)
}

/// Neu installieren geht nur, wenn alle dafür nötigen Lizenzen eingetragen sind (sonst würde nur
/// gesichert und dann auf die Lizenz gewartet).
async fn install_licenses_present(s: &AppState, row: &ServerRow) -> ApiResult<()> {
    if let Some(t) = template_of(s, row).await? {
        let env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
        if let Some(v) = t.missing_install_licenses(&env).first() {
            return Err(ApiError::Conflict(format!("Bitte zuerst „{}“ eintragen – die Installation braucht ihn", v.name)));
        }
    }
    Ok(())
}

/// Unterstützt das Gem Updates beim Start (eigenes Update-Skript, AUTO_UPDATE oder SteamCMD)? Und ist es an?
/// Mit Gem-Variable `AUTO_UPDATE` entscheidet deren Wert, sonst die interne Einstellung (`auto_update`).
/// Standard: an.
pub fn update_info(t: &Template, env: &Value, internal: Option<bool>) -> (bool, bool) {
    let env: BTreeMap<String, String> = serde_json::from_value(env.clone()).unwrap_or_default();
    (t.updates_supported(), t.auto_update_effective(&env, internal))
}

/// Interne Auto-Update-Einstellung (für Gems ohne eigene `AUTO_UPDATE`-Variable); `None` = nie umgeschaltet.
pub async fn auto_update_setting(s: &AppState, id: Uuid) -> ApiResult<Option<bool>> {
    let (v,): (Option<bool>,) = sqlx::query_as("SELECT auto_update FROM servers_all WHERE id = $1").bind(id).fetch_one(&s.db).await?;
    Ok(v)
}

#[derive(Deserialize)]
struct AutoUpdateReq {
    enabled: bool,
}

/// Schalter „Beim Start automatisch aktualisieren“ (darf auch der Kunde). Definiert das Gem die
/// Variable `AUTO_UPDATE` selbst (Steam-Spiele wie Valheim, ARK, Satisfactory), wird sie gesetzt;
/// sonst (Minecraft, Rust, Factorio …) nur die interne Einstellung – die Variablen bleiben unberührt.
async fn set_auto_update(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<AutoUpdateReq>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "settings").await?;
    not_suspended(&row)?;
    let template = template_of(&s, &row).await?.ok_or_else(|| bad("Server hat kein Gem"))?;
    if !template.updates_supported() {
        return Err(bad("Dieses Spiel unterstützt keine automatischen Updates beim Start"));
    }
    let node = s.node(row.node_id).await?;
    if template.defines_auto_update() {
        let mut env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
        env.insert("AUTO_UPDATE".into(), if req.enabled { "1" } else { "0" }.into());
        node.patch(&format!("/api/servers/{id}"), &json!({ "env": env })).await?;
        sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(id).bind(json!(env)).execute(&s.db).await?;
    } else {
        node.patch(&format!("/api/servers/{id}"), &json!({ "auto_update": req.enabled })).await?;
        sqlx::query("UPDATE servers_all SET auto_update = $2 WHERE id = $1").bind(id).bind(req.enabled).execute(&s.db).await?;
    }
    s.audit(Some(user.id), Some(id), "server.auto_update", json!({ "enabled": req.enabled })).await;
    Ok(Json(json!({ "auto_update": req.enabled })))
}

async fn update_variables(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(input): Json<BTreeMap<String, String>>) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "settings").await?;
    not_suspended(&row)?;
    let template = template_of(&s, &row).await?.ok_or_else(|| bad("Server hat kein Gem"))?;
    let mut current: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    // Konto-Zugangsdaten werden nie angezeigt: Leer mitgeschickt heißt „unverändert lassen“.
    let mut input = input;
    input.retain(|k, v| !(v.is_empty() && template.variables.iter().any(|t| &t.env == k && t.write_only()) && current.get(k).is_some_and(|c| !c.is_empty())));
    // Nur geänderte Werte auf Berechtigung prüfen (gesperrte Variablen dürfen unverändert mitkommen) …
    let changed: BTreeMap<String, String> = input.into_iter().filter(|(k, v)| current.get(k) != Some(v)).collect();
    crate::routes::check_changes(&template, &changed, user.is_admin)?;
    current.extend(changed.clone());
    // … und danach den Gesamtstand gegen alle Regeln.
    let final_env = crate::routes::validate_stored(&template, &current)?;
    s.node(row.node_id).await?.patch(&format!("/api/servers/{id}"), &json!({ "env": final_env })).await?;
    sqlx::query("UPDATE servers SET env = $2 WHERE id = $1").bind(id).bind(json!(final_env)).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "server.variables", json!({ "changed": changed.keys().collect::<Vec<_>>() })).await;
    // Port-Variable geändert (z. B. RCON eingeschaltet): gleich einen eigenen Port zuteilen.
    if template.port_vars().iter().any(|v| changed.contains_key(&v.env)) {
        crate::routes::ports::assign_port_vars(&s, id).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------- Konsole (WebSocket-Proxy) ----------------

#[derive(Deserialize)]
struct TicketQuery {
    ticket: Option<String>,
}

const TICKET_SECS: u64 = 60;

/// Einmal-Ticket für eine Konsole, die auf der Webseite des Betreibers eingebettet ist.
/// Die Webseite holt es serverseitig (API-Schlüssel), der Browser verbindet sich damit direkt.
async fn console_ticket(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "console").await?;
    not_suspended(&row)?;
    let ticket = crate::crypto::random_token(32);
    {
        let mut t = s.console_tickets.lock().unwrap();
        t.retain(|_, (_, exp)| *exp > std::time::Instant::now());
        t.insert(crate::crypto::sha256_hex(&ticket), (id, std::time::Instant::now() + std::time::Duration::from_secs(TICKET_SECS)));
    }
    let ws_base = s.public_url().replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    Ok(Json(json!({ "ticket": ticket, "websocket_url": format!("{ws_base}/api/servers/{id}/ws?ticket={ticket}"), "expires_in": TICKET_SECS })))
}

/// Neues SFTP-Passwort nur für diesen Server (z. B. Headless: Kunde kennt kein Panel-Passwort).
async fn sftp_password(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load(&s, &user, id).await?;
    not_suspended(&row)?;
    let password = crate::crypto::random_token(18);
    let pw = password.clone();
    let hash = tokio::task::spawn_blocking(move || crate::auth::hash_password(&pw)).await.map_err(anyhow::Error::from)??;
    sqlx::query("UPDATE servers SET sftp_password_hash = $2 WHERE id = $1").bind(id).bind(hash).execute(&s.db).await?;
    let (owner,): (String,) = sqlx::query_as("SELECT username FROM users WHERE id = $1").bind(row.owner_id).fetch_one(&s.db).await?;
    let (node_ip,): (String,) = sqlx::query_as("SELECT public_ip FROM nodes WHERE id = $1").bind(row.node_id).fetch_one(&s.db).await?;
    s.audit(Some(user.id), Some(id), "sftp.password", json!({})).await;
    Ok(Json(json!({ "host": node_ip, "port": 2022, "username": crate::routes::remote::sftp_username(&owner, id), "password": password })))
}

async fn websocket(State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<TicketQuery>, headers: HeaderMap, ws: WebSocketUpgrade) -> ApiResult<Response> {
    // Eingebettete Konsole: Einmal-Ticket statt Sitzung (Origin egal – das Ticket ist geheim und einmalig).
    if let Some(ticket) = q.ticket {
        let entry = s.console_tickets.lock().unwrap().remove(&crate::crypto::sha256_hex(&ticket));
        let valid = entry.is_some_and(|(sid, exp)| sid == id && exp > std::time::Instant::now());
        if !valid {
            return Err(ApiError::Unauthorized);
        }
        let row: ServerRow = sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers WHERE id = $1 AND tenant_id = $2")).bind(id).bind(s.tenant_id).fetch_one(&s.db).await?;
        not_suspended(&row)?;
        let node = s.node(row.node_id).await?;
        let path = format!("/api/servers/{id}/ws");
        return Ok(ws.on_upgrade(move |socket| proxy(socket, node, path)));
    }
    // Cross-Site-WebSocket-Hijacking verhindern: Origin muss zum Host passen.
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let origin_host = origin.split_once("://").map(|(_, h)| h).unwrap_or_default();
    if origin_host != host {
        return Err(ApiError::Forbidden);
    }
    let user = user_from_headers(&s, &headers).await?;
    if !user.is_admin && !crate::apikey::customer_login_allowed(&s).await {
        return Err(ApiError::Denied(crate::auth::CUSTOMER_LOGIN_OFF.into()));
    }
    // Unterbenutzer ohne Konsolen-Recht sehen nur Status und Auslastung, keine Ausgaben/Befehle.
    let acc = access(&s, &user, id).await?;
    let console = acc.can("console");
    let commands = console && !crate::demo::enabled(&s);
    let row = acc.row;
    not_suspended(&row)?;
    let node = s.node(row.node_id).await?;
    let path = format!("/api/servers/{id}/ws");
    Ok(ws.on_upgrade(move |socket| proxy_mode(socket, node, path, console, commands)))
}

/// Gem mit grafischer Oberfläche (Reiter „Bildschirm“ im Panel).
fn has_desktop(t: &Template) -> bool {
    t.features.iter().any(|f| f == "desktop")
}

/// Wer den Bildschirm bedient, steuert den Server wie über die Konsole → gleiches Recht.
async fn desktop_row(s: &AppState, user: &CurrentUser, id: Uuid) -> ApiResult<ServerRow> {
    let row = access(s, user, id).await?.require("console")?;
    not_suspended(&row)?;
    if !template_of(s, &row).await?.as_ref().is_some_and(has_desktop) {
        return Err(ApiError::NotFound);
    }
    Ok(row)
}

/// Bereitschaft + VNC-Passwort des Bildschirms (nur für Berechtigte).
async fn desktop_info(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = desktop_row(&s, &user, id).await?;
    let info: Value = s.node(row.node_id).await?.get(&format!("/api/servers/{id}/desktop")).await?;
    Ok(Json(json!({
        "ready": info.get("ready").and_then(Value::as_bool).unwrap_or(false),
        "reason": info.get("reason").cloned().unwrap_or(Value::Null),
        "password": info.get("password").and_then(Value::as_str).unwrap_or_default(),
    })))
}

/// Bildschirm als WebSocket: VNC-Daten unverändert zwischen Browser und Node durchreichen.
async fn desktop_ws(State(s): State<AppState>, Path(id): Path<Uuid>, headers: HeaderMap, ws: WebSocketUpgrade) -> ApiResult<Response> {
    // Wie bei der Konsole: nur von der eigenen Seite aus (kein Cross-Site-WebSocket-Hijacking).
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if origin.split_once("://").map(|(_, h)| h).unwrap_or_default() != host {
        return Err(ApiError::Forbidden);
    }
    let user = user_from_headers(&s, &headers).await?;
    if !user.is_admin && !crate::apikey::customer_login_allowed(&s).await {
        return Err(ApiError::Denied(crate::auth::CUSTOMER_LOGIN_OFF.into()));
    }
    let row = desktop_row(&s, &user, id).await?;
    let node = s.node(row.node_id).await?;
    s.audit(Some(user.id), Some(id), "desktop.open", json!({})).await;
    let path = format!("/api/servers/{id}/desktop/ws");
    Ok(ws.max_message_size(4 << 20).on_upgrade(move |socket| desktop_proxy(socket, node, path)))
}

async fn desktop_proxy(client: WebSocket, node: crate::node_client::NodeClient, path: String) {
    let (mut c_tx, mut c_rx) = client.split();
    let upstream = match node.connect_ws(&path).await {
        Ok(ws) => ws,
        Err(e) => {
            tracing::info!("Bildschirm: {e}");
            let _ = c_tx.send(AxMsg::Close(Some(axum::extract::ws::CloseFrame { code: 4000, reason: "Bildschirm nicht bereit – läuft der Server?".into() }))).await;
            return;
        }
    };
    let (mut u_tx, mut u_rx) = upstream.split();
    let down = async {
        while let Some(Ok(msg)) = u_rx.next().await {
            match msg {
                TMsg::Binary(b) => {
                    if c_tx.send(AxMsg::Binary(b)).await.is_err() {
                        break;
                    }
                }
                TMsg::Close(_) => break,
                _ => {}
            }
        }
        let _ = c_tx.send(AxMsg::Close(None)).await;
    };
    let up = async {
        while let Some(Ok(msg)) = c_rx.next().await {
            match msg {
                AxMsg::Binary(b) => {
                    if u_tx.send(TMsg::Binary(b)).await.is_err() {
                        break;
                    }
                }
                AxMsg::Close(_) => break,
                _ => {}
            }
        }
        let _ = u_tx.close().await;
    };
    tokio::select! { _ = down => {}, _ = up => {} }
}

async fn proxy(client: WebSocket, node: crate::node_client::NodeClient, path: String) {
    proxy_mode(client, node, path, true, true).await
}

/// `console`: Ausgaben sehen; `commands`: Befehle senden (in der Demo aus).
async fn proxy_mode(client: WebSocket, node: crate::node_client::NodeClient, path: String, console: bool, commands: bool) {
    let (mut c_tx, mut c_rx) = client.split();
    let upstream = match node.connect_ws(&path).await {
        Ok(ws) => ws,
        Err(e) => {
            tracing::warn!("Konsole: Node nicht erreichbar: {e}");
            let msg = json!({"event": "error", "data": "Node nicht erreichbar"}).to_string();
            let _ = c_tx.send(AxMsg::Text(msg.into())).await;
            return;
        }
    };
    let (mut u_tx, mut u_rx) = upstream.split();
    let down = async {
        while let Some(Ok(msg)) = u_rx.next().await {
            if let TMsg::Text(t) = msg {
                if !console {
                    let event = serde_json::from_str::<Value>(t.as_str()).ok().and_then(|v| v.get("event").and_then(Value::as_str).map(str::to_string));
                    if !matches!(event.as_deref(), Some("status" | "stats")) {
                        continue;
                    }
                }
                if c_tx.send(AxMsg::Text(t.as_str().into())).await.is_err() {
                    break;
                }
            }
        }
    };
    let up = async {
        while let Some(Ok(msg)) = c_rx.next().await {
            let AxMsg::Text(t) = msg else { continue };
            // Über die Konsole nur Befehle; Power-Aktionen laufen über die REST-API (mit Audit-Log).
            let allowed = commands && serde_json::from_str::<Value>(t.as_str()).ok().is_some_and(|v| v.get("event").and_then(Value::as_str) == Some("command"));
            if allowed && u_tx.send(TMsg::Text(t.as_str().into())).await.is_err() {
                break;
            }
        }
    };
    tokio::select! { _ = down => {}, _ = up => {} }
}

// ---------------- Dateien ----------------

#[derive(Deserialize)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

fn enc(p: &str) -> String {
    p.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

async fn files_list(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<PathQuery>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    not_suspended(&row)?;
    Ok(Json(s.node(row.node_id).await?.get(&format!("/api/servers/{id}/files/list?path={}", enc(&q.path))).await?))
}

async fn files_read(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<PathQuery>) -> ApiResult<Response> {
    let row = load_perm(&s, &user, id, "files").await?;
    not_suspended(&row)?;
    let data = s.node(row.node_id).await?.get_bytes(&format!("/api/servers/{id}/files/contents?path={}", enc(&q.path))).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], data).into_response())
}

async fn files_write(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<PathQuery>, body: Bytes) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    not_suspended(&row)?;
    if body.len() > MAX_UPLOAD {
        return Err(bad("Datei zu groß (max. 16 MB)"));
    }
    s.node(row.node_id).await?.put_bytes(&format!("/api/servers/{id}/files/contents?path={}", enc(&q.path)), body.to_vec()).await?;
    s.audit(Some(user.id), Some(id), "files.write", json!({ "path": q.path })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// delete / mkdir / rename: Body wird unverändert an den Node gereicht.
async fn files_post(
    user: CurrentUser,
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    uri: axum::http::Uri,
    Json(body): Json<Value>,
) -> ApiResult<StatusCode> {
    let row = load_perm(&s, &user, id, "files").await?;
    not_suspended(&row)?;
    let op = uri.path().rsplit('/').next().unwrap_or_default().to_string();
    // Nur die bekannten Felder an den Node weiterreichen (keine unerwarteten Zusatzoptionen).
    let field = |k: &str| body.get(k).and_then(Value::as_str).filter(|v| v.len() <= 4096).map(str::to_string).ok_or_else(|| bad(format!("{k} fehlt")));
    let body = match op.as_str() {
        "rename" => json!({ "from": field("from")?, "to": field("to")? }),
        "delete" | "mkdir" => json!({ "path": field("path")? }),
        _ => return Err(ApiError::NotFound),
    };
    s.node(row.node_id).await?.post(&format!("/api/servers/{id}/files/{op}"), &body).await?;
    s.audit(Some(user.id), Some(id), &format!("files.{op}"), body).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Packen/Entpacken im Dateimanager. Gleiche Berechtigung wie andere Dateiänderungen
/// („files“); der Node prüft Pfade und Speicherplatz.
async fn files_archive(
    user: CurrentUser,
    State(s): State<AppState>,
    Path(id): Path<Uuid>,
    uri: axum::http::Uri,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "files").await?;
    not_suspended(&row)?;
    let op = uri.path().rsplit('/').next().unwrap_or_default().to_string();
    let text = |k: &str, max: usize| body.get(k).and_then(Value::as_str).filter(|v| v.len() <= max).map(str::to_string);
    let root = text("root", 4096).unwrap_or_default();
    let body = match op.as_str() {
        "compress" => {
            let files: Vec<String> = body
                .get("files")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty() && a.len() <= 1000)
                .ok_or_else(|| bad("files fehlt"))?
                .iter()
                .map(|v| v.as_str().filter(|n| !n.is_empty() && n.len() <= 255 && !n.contains('/')).map(str::to_string))
                .collect::<Option<_>>()
                .ok_or_else(|| bad("ungültiger Dateiname"))?;
            json!({ "root": root, "files": files })
        }
        "decompress" => {
            let file = text("file", 255).ok_or_else(|| bad("file fehlt"))?;
            if file.is_empty() || file.contains('/') || file == ".." {
                return Err(bad("ungültiger Dateiname"));
            }
            json!({ "root": root, "file": file })
        }
        _ => return Err(ApiError::NotFound),
    };
    let stats = s.node(row.node_id).await?.post_long(&format!("/api/servers/{id}/files/{op}"), &body).await?;
    s.audit(Some(user.id), Some(id), &format!("files.{op}"), body).await;
    Ok(Json(stats))
}

// ---------------- Java-/Image- und Versionswechsel ----------------

/// Aktueller Wert einer Variable (gespeichert oder Standard der Vorlage).
pub(crate) fn current_value(t: &Template, env: &Value, var: &str) -> String {
    env.get(var)
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| t.variables.iter().find(|v| v.env == var).map(|v| v.default.clone()))
        .unwrap_or_default()
}

/// Hinweis, wenn ein Image nicht zur Spielversion passt (Warnung, keine Sperre – es gibt Sonderfälle).
fn compat_warning(t: &Template, version: &str, image: &str) -> Option<String> {
    let c = t.check_compat(version)?;
    if !c.known || c.allowed.iter().any(|a| a == image) {
        return None;
    }
    let label = |img: &str| t.images.iter().find(|i| i.image == img).map_or(img.to_string(), |i| i.label.clone());
    let fits = c.allowed.iter().map(|a| label(a)).collect::<Vec<_>>().join(", ");
    Some(format!("{} passt laut Gem nicht zu Version {version} (passend: {}). Der Server startet damit wahrscheinlich nicht.", label(image), if fits.is_empty() { "keins der Images".into() } else { fits }))
}

#[derive(Deserialize)]
struct ImageReq {
    image: String,
}

/// Image (z. B. Java-Version) wechseln – nur aus der Liste der Vorlage, wirkt beim nächsten Start.
async fn set_image(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<ImageReq>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "settings").await?;
    not_suspended(&row)?;
    let t = template_of(&s, &row).await?.ok_or_else(|| bad("Server hat kein Gem"))?;
    if !t.images.iter().any(|i| i.image == req.image) {
        return Err(bad("Dieses Image gehört nicht zum Gem"));
    }
    s.node(row.node_id).await?.patch(&format!("/api/servers/{id}"), &json!({ "image": req.image })).await?;
    sqlx::query("UPDATE servers SET image = $2 WHERE id = $1").bind(id).bind(&req.image).execute(&s.db).await?;
    s.audit(Some(user.id), Some(id), "server.image", json!({ "from": row.image, "to": req.image })).await;
    let warning = t.effective_compat().and_then(|c| compat_warning(&t, &current_value(&t, &row.env, &c.variable), &req.image));
    Ok(Json(json!({ "image": req.image, "warning": warning })))
}

#[derive(Deserialize)]
struct CompatQuery {
    version: String,
}

/// Vorschau: Welche Images passen zu einer Spielversion?
async fn compat_preview(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Query(q): Query<CompatQuery>) -> ApiResult<Json<Value>> {
    let row = access(&s, &user, id).await?.row;
    let t = template_of(&s, &row).await?.ok_or_else(|| bad("Server hat kein Gem"))?;
    if q.version.len() > 64 {
        return Err(bad("Version zu lang"));
    }
    Ok(Json(json!(t.check_compat(q.version.trim()))))
}

#[derive(Deserialize)]
struct VersionReq {
    version: String,
    /// Ohne Angabe: Empfehlung für die Version (sonst bleibt das aktuelle Image).
    image: Option<String>,
}

/// Spielversion wechseln: Variable setzen, passendes Image wählen und neu installieren.
/// Die Installation läuft im vorhandenen Serverordner – Welten, Plugins und Einstellungen bleiben.
async fn change_version(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<VersionReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "settings").await?;
    not_suspended(&row)?;
    let t = template_of(&s, &row).await?.ok_or_else(|| bad("Server hat kein Gem"))?;
    let compat = t.effective_compat().ok_or_else(|| bad("Für dieses Spiel gibt es keinen Versionswechsel"))?;
    let version = req.version.trim().to_string();
    // Gleiche Regeln wie bei Startparametern (Rechte, Pflicht, keine Shell-Zeichen …).
    let mut env: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    let changed = BTreeMap::from([(compat.variable.clone(), version.clone())]);
    validate_variables(&t, &changed, user.is_admin)?;
    env.extend(changed);
    let env = crate::routes::validate_stored(&t, &env)?;
    let check = t.check_compat(&version);
    let image = match &req.image {
        Some(img) if t.images.iter().any(|i| &i.image == img) => img.clone(),
        Some(_) => return Err(bad("Dieses Image gehört nicht zum Gem")),
        None => check.as_ref().and_then(|c| c.recommended.clone()).unwrap_or_else(|| row.image.clone()),
    };
    if let Some(v) = t.missing_install_licenses(&env).first() {
        return Err(ApiError::Conflict(format!("Bitte zuerst „{}“ eintragen – die Installation braucht ihn", v.name)));
    }
    // Installieren geht nur bei gestopptem Server.
    // Live abfragen (nicht den kurzen Status-Cache): direkt nach dem Stoppen soll der Wechsel klappen.
    let live: Value = s.node(row.node_id).await?.get(&format!("/api/servers/{id}")).await?;
    if live.get("state").and_then(Value::as_str).is_some_and(|st| st != "offline") {
        return Err(ApiError::Conflict("Bitte den Server zuerst stoppen – danach wird die neue Version installiert.".into()));
    }
    let node = s.node(row.node_id).await?;
    node.patch(&format!("/api/servers/{id}"), &json!({ "env": env, "image": image })).await?;
    sqlx::query("UPDATE servers SET env = $2, image = $3 WHERE id = $1").bind(id).bind(json!(env)).bind(&image).execute(&s.db).await?;
    let backup = auto_backup(&s, &row, &format!("Vor Wechsel auf {version}"), user.id).await;
    node.post(&format!("/api/servers/{id}/install"), &json!({ "backup_id": backup })).await?;
    s.audit(Some(user.id), Some(id), "server.version", json!({ "version": version, "image": image })).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "version": version, "image": image, "backup": backup.is_some(), "warning": compat_warning(&t, &version, &image) }))))
}
