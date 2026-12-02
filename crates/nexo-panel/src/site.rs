//! Domain dieser Installation (im Einrichtungsassistenten gewählt oder aus `PANEL_DOMAIN`).

use anyhow::Result;
use nexo_common::env_or;
use sqlx::PgPool;
use std::sync::{Arc, RwLock};

pub struct Site {
    domain: RwLock<String>,
}

impl Site {
    pub async fn init(db: &PgPool) -> Result<Arc<Self>> {
        let row: Option<(Option<String>,)> = sqlx::query_as("SELECT domain FROM setup_state WHERE id = 1").fetch_optional(db).await?;
        let domain = row.and_then(|(d,)| d).filter(|d| !d.is_empty()).unwrap_or_else(|| env_or("PANEL_DOMAIN", "").trim().to_lowercase());
        Ok(Arc::new(Self { domain: RwLock::new(domain) }))
    }

    pub fn domain(&self) -> String {
        self.domain.read().unwrap().clone()
    }

    pub fn set_domain(&self, domain: &str) {
        *self.domain.write().unwrap() = domain.trim().to_lowercase();
    }
}
