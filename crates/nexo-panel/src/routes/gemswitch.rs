//! Spiel wechseln: Kunden stellen ihren Server selbst auf ein anderes Gem um (nur auf Gems, die der
//! Hoster freigegeben hat). Vorher automatisch ein Backup; alte Dateien auf Wunsch löschen.

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    routes::{servers::load_perm, validate_variables},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
    Json, Router,
};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/gems", get(choices))
        .route("/api/servers/{id}/gem", axum::routing::post(switch))
        .route("/api/admin/templates/{id}/selectable", put(set_selectable))
}

#[derive(Deserialize)]
struct SelectableReq {
    selectable: bool,
}

async fn set_selectable(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<SelectableReq>) -> ApiResult<StatusCode> {
    let res = sqlx::query("UPDATE templates SET customer_selectable = $3 WHERE id = $1 AND tenant_id = $2").bind(id).bind(s.tenant_id).bind(r.selectable).execute(&s.db).await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    s.audit(Some(admin.id), None, "template.selectable", json!({ "template": id, "selectable": r.selectable })).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Gems, auf die dieser Server wechseln darf.
async fn choices(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row = load_perm(&s, &user, id, "settings").await?;
    let rows: Vec<(Uuid, String, String, Option<String>, Value)> = sqlx::query_as(
        "SELECT id, name, category, icon, data->'description' FROM templates WHERE tenant_id = $1 AND (customer_selectable OR $2) ORDER BY category, name",
    )
    .bind(s.tenant_id)
    .bind(user.is_admin)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(json!({
        "current": row.template_id,
        "gems": rows.into_iter().map(|(tid, name, category, icon, desc)| json!({
            "id": tid, "name": name, "category": category, "description": desc,
            "icon": crate::routes::design::icon_value(Some(tid), icon.as_deref()),
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct SwitchReq {
    template_id: Uuid,
    /// Alle bisherigen Dateien löschen (sonst bleiben Welten/Konfigurationen liegen).
    #[serde(default)]
    wipe: bool,
}

async fn switch(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(r): Json<SwitchReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = load_perm(&s, &user, id, "settings").await?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    if row.template_id == Some(r.template_id) {
        return Err(bad("Das ist schon das aktuelle Spiel"));
    }
    let t: Option<(Value, bool, String)> = sqlx::query_as("SELECT data, customer_selectable, name FROM templates WHERE id = $1 AND tenant_id = $2")
        .bind(r.template_id)
        .bind(s.tenant_id)
        .fetch_optional(&s.db)
        .await?;
    let (data, selectable, gem_name) = t.ok_or(ApiError::NotFound)?;
    if !selectable && !user.is_admin {
        return Err(ApiError::Denied("Auf dieses Spiel kann nicht gewechselt werden".into()));
    }
    let template: Template = serde_json::from_value(data.clone()).map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    let node = s.node(row.node_id).await?;
    let live: Value = node.get(&format!("/api/servers/{id}")).await?;
    if live["state"] != "offline" {
        return Err(ApiError::Conflict("Bitte den Server zuerst stoppen".into()));
    }
    // Werte gleichnamiger Variablen mitnehmen (z. B. Version, Server-Datei), sonst Standardwerte.
    let old: BTreeMap<String, String> = serde_json::from_value(row.env.clone()).unwrap_or_default();
    // Nur Werte, die der Kunde im neuen Spiel selbst ändern darf (sonst ließen sich gesperrte
    // Variablen über einen Spielwechsel setzen) – und mit denselben Prüfungen wie bei Eingaben.
    let carried: BTreeMap<String, String> = template
        .variables
        .iter()
        .filter(|v| user.is_admin || v.customer_editable())
        .filter_map(|v| old.get(&v.env).map(|x| (v.env.clone(), x.clone())))
        .collect();
    let env = validate_variables(&template, &carried, user.is_admin).or_else(|_| validate_variables(&template, &BTreeMap::new(), true))?;
    // Unterserver: Gem muss als Unterserver erlaubt sein und mit dessen RAM auskommen.
    if !user.is_admin && crate::routes::split::parent_of(&s, id).await?.is_some() {
        if template.split == Some(false) {
            return Err(ApiError::Denied("Dieses Spiel kann nicht als Unterserver laufen".into()));
        }
        if template.min_memory_mb.is_some_and(|m| row.memory_mb > 0 && row.memory_mb < m) {
            return Err(ApiError::Conflict(format!("Dieses Spiel braucht mindestens {} MB RAM", template.min_memory_mb.unwrap_or(0))));
        }
    }
    let image = template
        .effective_compat()
        .and_then(|c| template.check_compat(env.get(&c.variable).map(String::as_str).unwrap_or("latest")))
        .and_then(|c| c.recommended)
        .or_else(|| template.images.first().map(|i| i.image.clone()))
        .ok_or_else(|| bad("Gem ohne Image"))?;
    // Automatisches Backup (wenn im Paket) – der Node erstellt es direkt vor dem Löschen/Installieren.
    let backup = if row.backup_limit > 0 {
        crate::routes::backups::reserve(&s, &row, &format!("Vor Wechsel auf {gem_name}"), true, Some(user.id), &[]).await.ok()
    } else {
        None
    };
    node.patch(&format!("/api/servers/{id}"), &json!({ "template": data, "env": env, "image": image })).await?;
    sqlx::query("UPDATE servers SET template_id = $2, env = $3, image = $4 WHERE id = $1").bind(id).bind(r.template_id).bind(json!(env)).bind(&image).execute(&s.db).await?;
    if r.wipe {
        sqlx::query("DELETE FROM server_addons WHERE server_id = $1").bind(id).execute(&s.db).await?;
    }
    node.post(&format!("/api/servers/{id}/install"), &json!({ "backup_id": backup, "wipe": r.wipe })).await?;
    // Schlafmodus passend zum neuen Spiel (Abfrageart kann sich ändern).
    let fresh: crate::routes::servers::ServerRow = sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(id).fetch_one(&s.db).await?;
    let _ = crate::routes::sleep::push(&s, &fresh, crate::routes::sleep::settings(&s).await).await;
    s.audit(Some(user.id), Some(id), "server.gem", json!({ "template": r.template_id, "name": gem_name, "wipe": r.wipe })).await;
    crate::webhooks::emit_server(&s, "server.gem_changed", id, json!({ "template_id": r.template_id, "template": gem_name })).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "backup": backup.is_some(), "image": image }))))
}
