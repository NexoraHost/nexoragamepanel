//! Rückkanal vom Node zum Panel (z. B. SFTP-Anmeldungen prüfen).
//!
//! Das Panel teilt dem Node beim Verbinden seine Adresse und die Node-ID mit (`PUT /api/panel`).
//! Der Node authentifiziert sich beim Panel mit seinem eigenen Token.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::RwLock, time::Duration};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelLink {
    pub url: String,
    pub node_id: Uuid,
}

/// Wie lange eine zuletzt vom Panel bestätigte SFTP-Anmeldung gilt, falls das Panel ausfällt.
const SFTP_FALLBACK: Duration = Duration::from_secs(24 * 3600);

pub struct PanelClient {
    link: RwLock<Option<PanelLink>>,
    /// Zuletzt vom Panel bestätigte SFTP-Anmeldungen (nur im Arbeitsspeicher): Fingerabdruck aus
    /// Node-Token, Benutzer und Passwort → Freigabe. Wird NUR genutzt, wenn das Panel nicht
    /// erreichbar ist – sonst entscheidet immer das Panel (gesperrte/geänderte Zugänge sofort wirksam).
    sftp_cache:
        std::sync::Mutex<std::collections::HashMap<[u8; 32], (SftpGrant, std::time::Instant)>>,
    path: PathBuf,
    http: reqwest::Client,
    token: String,
}

/// Ergebnis einer SFTP-Anmeldung.
#[derive(Debug, Clone, Deserialize)]
pub struct SftpGrant {
    pub server_id: Uuid,
    pub username: String,
}

impl PanelClient {
    pub fn load(path: PathBuf, token: String) -> Result<Self> {
        let link = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        Ok(Self {
            link: RwLock::new(link),
            sftp_cache: Default::default(),
            path,
            http: reqwest::Client::builder()
                .user_agent(concat!("NexoraGamePanel-Node/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()?,
            token,
        })
    }

    pub fn set(&self, link: PanelLink) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // Über diesen Rückkanal laufen SFTP-Passwörter und das Node-Token: unverschlüsselt nur lokal.
        let local_http = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|p| {
                link.url.starts_with(p) && link.url[p.len()..].starts_with([':', '/'])
                    || link.url == *p
            });
        anyhow::ensure!(
            link.url.starts_with("https://") || local_http,
            "Panel-URL muss mit https:// beginnen"
        );
        let tmp = self.path.with_extension("tmp");
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::remove_file(&tmp);
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(&link)?)?;
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&tmp, &self.path)?;
        tracing::info!(url = %link.url, node = %link.node_id, "Panel-Verbindung gespeichert");
        *self.link.write().unwrap() = Some(link);
        Ok(())
    }

    pub fn linked(&self) -> bool {
        self.link.read().unwrap().is_some()
    }

    /// Fragt das Panel, ob Benutzer/Passwort Zugriff auf einen Server dieses Nodes geben.
    /// `Ok(None)` = abgelehnt.
    fn sftp_key(&self, username: &str, password: &str) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for part in [self.token.as_str(), username, password] {
            h.update((part.len() as u64).to_le_bytes());
            h.update(part.as_bytes());
        }
        h.finalize().into()
    }

    /// SFTP-Anmeldung prüfen. Ist das Panel nicht erreichbar, gilt eine in den letzten 24 Stunden
    /// vom Panel bestätigte Anmeldung (gleicher Benutzer, gleiches Passwort) weiter – Kunden kommen
    /// so auch bei einem Panel-Ausfall an ihre Dateien.
    pub async fn sftp_auth(
        &self,
        username: &str,
        password: &str,
        ip: &str,
    ) -> Result<Option<SftpGrant>> {
        let key = self.sftp_key(username, password);
        match self.sftp_auth_panel(username, password, ip).await {
            Ok(Some(grant)) => {
                let mut cache = self.sftp_cache.lock().unwrap();
                cache.retain(|_, (_, at)| at.elapsed() < SFTP_FALLBACK);
                if cache.len() < 10_000 {
                    cache.insert(key, (grant.clone(), std::time::Instant::now()));
                }
                Ok(Some(grant))
            }
            Ok(None) => {
                self.sftp_cache.lock().unwrap().remove(&key);
                Ok(None)
            }
            Err(e) => {
                let cached = self
                    .sftp_cache
                    .lock()
                    .unwrap()
                    .get(&key)
                    .filter(|(_, at)| at.elapsed() < SFTP_FALLBACK)
                    .map(|(g, _)| g.clone());
                match cached {
                    Some(grant) => {
                        tracing::warn!(user = %grant.username, "Panel nicht erreichbar ({e:#}) – SFTP-Anmeldung aus letzter Bestätigung");
                        Ok(Some(grant))
                    }
                    None => Err(e),
                }
            }
        }
    }

    async fn sftp_auth_panel(
        &self,
        username: &str,
        password: &str,
        ip: &str,
    ) -> Result<Option<SftpGrant>> {
        let Some(link) = self.link.read().unwrap().clone() else {
            anyhow::bail!("Node ist noch mit keinem Panel verbunden");
        };
        let resp = self
            .http
            .post(format!(
                "{}/api/remote/sftp-auth",
                link.url.trim_end_matches('/')
            ))
            .bearer_auth(&self.token)
            .header("x-node-id", link.node_id.to_string())
            .header("x-nexo-request", "1")
            .json(&serde_json::json!({ "username": username, "password": password, "ip": ip }))
            .send()
            .await
            .context("Panel nicht erreichbar")?;
        if resp.status().is_success() {
            return Ok(Some(resp.json().await?));
        }
        if resp.status().is_client_error() {
            return Ok(None);
        }
        anyhow::bail!("Panel antwortet mit {}", resp.status())
    }

    /// Steam-Download-Konto des Hosters für die Installation eines Servers (None: keins hinterlegt
    /// oder für diesen Server nicht vorgesehen).
    pub async fn steam_account(&self, server_id: Uuid) -> Result<Option<(String, String)>> {
        let Some(link) = self.link.read().unwrap().clone() else {
            return Ok(None);
        };
        let resp = self
            .http
            .post(format!("{}/api/remote/steam-account", link.url.trim_end_matches('/')))
            .bearer_auth(&self.token)
            .header("x-node-id", link.node_id.to_string())
            .header("x-nexo-request", "1")
            .json(&serde_json::json!({ "server_id": server_id }))
            .send()
            .await
            .context("Panel nicht erreichbar")?;
        if resp.status().is_client_error() {
            return Ok(None);
        }
        anyhow::ensure!(resp.status().is_success(), "Panel antwortet mit {}", resp.status());
        #[derive(Deserialize)]
        struct Acct {
            user: String,
            password: String,
        }
        let a: Acct = resp.json().await?;
        Ok(Some((a.user, a.password)))
    }
}
