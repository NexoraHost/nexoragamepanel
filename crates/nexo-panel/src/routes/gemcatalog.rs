//! „Mitgelieferte Gems“: Der Gem-Katalog steckt im Panel selbst (Ordner `gems/` im Quellcode,
//! beim Bauen eingebettet). Übernommene Gems merken sich Kennung und Version – bringt ein
//! Panel-Update eine neuere Version mit, zeigt das Panel „Update verfügbar“ und gibt das Update
//! auf Wunsch an alle Server weiter.

use crate::{
    auth::AdminUser,
    error::{bad, ApiError, ApiResult},
    routes::admin::save_template,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use nexo_common::template::Template;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use uuid::Uuid;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/gems.rs"));
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/gem-catalog", get(list))
        .route("/api/admin/gem-catalog/{slug}/import", post(import))
}

/// Eine Datei in `gems/`.
#[derive(Debug, Clone, Deserialize)]
pub struct BundledGem {
    pub slug: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// Bei jeder Änderung am Gem um 1 erhöhen – sonst bekommen bestehende Panels das Update nicht angeboten.
    pub version: i32,
    pub updated_at: DateTime<Utc>,
    pub gem: Value,
}

impl BundledGem {
    fn name(&self) -> String {
        self.gem.get("name").and_then(Value::as_str).unwrap_or(&self.slug).to_string()
    }
}

/// Alle mitgelieferten Gems (beim ersten Zugriff gelesen; fehlerhafte Dateien fallen schon im Test auf).
pub fn bundled() -> &'static [BundledGem] {
    static GEMS: OnceLock<Vec<BundledGem>> = OnceLock::new();
    GEMS.get_or_init(|| {
        embedded::BUNDLED
            .iter()
            .filter_map(|(slug, text)| match serde_json::from_str::<BundledGem>(text) {
                Ok(g) if g.slug == *slug => Some(g),
                Ok(g) => {
                    tracing::error!("gems/{slug}.json: Kennung „{}“ passt nicht zum Dateinamen", g.slug);
                    None
                }
                Err(e) => {
                    tracing::error!("gems/{slug}.json: {e}");
                    None
                }
            })
            .collect()
    })
}

/// Gems, die schon vor dem Katalog im Panel waren (mitgeliefert oder von Hand mit gleichem
/// Namen angelegt), dem Katalog zuordnen – sonst stünde dort „Hinzufügen“ und ein Klick legte
/// sie doppelt an. Version unbekannt → als „Update verfügbar“ markiert; nur eindeutige Namen.
async fn link_existing(s: &AppState, gems: &[BundledGem]) -> ApiResult<()> {
    for g in gems {
        sqlx::query(
            "UPDATE templates SET catalog_slug = $2, catalog_version = NULL
             WHERE id = (SELECT id FROM templates WHERE tenant_id = $1 AND catalog_slug IS NULL AND lower(btrim(name)) = lower(btrim($3))
                         AND (SELECT count(*) FROM templates t2 WHERE t2.tenant_id = $1 AND t2.catalog_slug IS NULL AND lower(btrim(t2.name)) = lower(btrim($3))) = 1)
               AND NOT EXISTS (SELECT 1 FROM templates WHERE tenant_id = $1 AND catalog_slug = $2)",
        )
        .bind(s.tenant_id)
        .bind(&g.slug)
        .bind(g.name())
        .execute(&s.db)
        .await?;
    }
    Ok(())
}

async fn list(AdminUser(_): AdminUser, State(s): State<AppState>) -> ApiResult<Json<Value>> {
    let gems = bundled();
    link_existing(&s, gems).await?;
    let local: Vec<(String, Uuid, Option<i32>)> =
        sqlx::query_as("SELECT catalog_slug, id, catalog_version FROM templates WHERE tenant_id = $1 AND catalog_slug IS NOT NULL").bind(s.tenant_id).fetch_all(&s.db).await?;
    let out: Vec<Value> = gems
        .iter()
        .map(|g| {
            let mine = local.iter().find(|(slug, ..)| slug == &g.slug);
            json!({
                "slug": g.slug, "name": g.name(), "category": g.category, "description": g.description, "icon": g.icon,
                "version": g.version, "updated_at": g.updated_at,
                "template_id": mine.map(|m| m.1),
                "installed_version": mine.and_then(|m| m.2),
                "update": mine.is_some_and(|m| m.2.unwrap_or(0) < g.version),
            })
        })
        .collect();
    Ok(Json(json!({ "available": true, "gems": out })))
}

/// Übernehmen bzw. aktualisieren. Bei einem Update bleiben Kategorie, Symbol und „für Kunden wählbar“.
async fn import(AdminUser(admin): AdminUser, State(s): State<AppState>, Path(slug): Path<String>) -> ApiResult<(StatusCode, Json<Value>)> {
    let g = bundled().iter().find(|g| g.slug == slug).ok_or(ApiError::NotFound)?;
    let version = g.version;
    let t: Template = serde_json::from_value(g.gem.clone()).map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    t.validate().map_err(|e| bad(format!("Gem ungültig: {e}")))?;
    let existing: Option<(Uuid, String)> = sqlx::query_as("SELECT id, category FROM templates WHERE tenant_id = $1 AND catalog_slug = $2")
        .bind(s.tenant_id)
        .bind(&slug)
        .fetch_optional(&s.db)
        .await?;
    if let Some((id, cat)) = existing {
        let (n, failed) = save_template(&s, id, t, &cat).await?;
        sqlx::query("UPDATE templates SET catalog_version = $2 WHERE id = $1").bind(id).bind(version).execute(&s.db).await?;
        s.audit(Some(admin.id), None, "template.catalog_update", json!({ "template": id, "slug": slug, "version": version, "servers": n, "failed": failed })).await;
        return Ok((StatusCode::OK, Json(json!({ "id": id, "updated": true, "version": version, "servers_updated": n - failed, "servers_failed": failed }))));
    }
    let mut t = t;
    let icon = t.icon.take().filter(|i| crate::routes::design::icon_value(None, Some(i)).is_some()).or_else(|| crate::routes::design::auto_icon(&t.name));
    let category = if g.category.trim().is_empty() { "Allgemein".to_string() } else { g.category.trim().chars().take(60).collect() };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO templates (id, tenant_id, name, category, data, icon, source, source_format, catalog_slug, catalog_version)
         VALUES ($1, $2, $3, $4, $5, $6, 'gem', NULL, $7, $8)",
    )
    .bind(id)
    .bind(s.tenant_id)
    .bind(&t.name)
    .bind(&category)
    .bind(serde_json::to_value(&t).map_err(anyhow::Error::from)?)
    .bind(&icon)
    .bind(&slug)
    .bind(version)
    .execute(&s.db)
    .await?;
    s.audit(Some(admin.id), None, "template.import", json!({ "template": id, "name": t.name, "source": "catalog", "slug": slug, "version": version })).await;
    crate::prefetch::spawn_all(&s);
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "updated": false, "version": version, "warnings": t.import_warnings() }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jede Datei in `gems/` muss lesbar und ein gültiges Gem sein – sonst schlägt der Build-Test fehl.
    #[test]
    fn all_bundled_gems_are_valid() {
        assert_eq!(bundled().len(), embedded::BUNDLED.len(), "eine Datei in gems/ ist fehlerhaft (siehe Log)");
        for g in bundled() {
            assert!((2..=63).contains(&g.slug.len()) && g.slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "{}: Kennung", g.slug);
            assert!(g.version >= 1, "{}: Version", g.slug);
            let t: Template = serde_json::from_value(g.gem.clone()).unwrap_or_else(|e| panic!("{}: {e}", g.slug));
            t.validate().unwrap_or_else(|e| panic!("{}: {e}", g.slug));
        }
    }
}
