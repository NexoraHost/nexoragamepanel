//! Dateien (Plugins, Mods) von freigegebenen Download-Servern in den Serverordner laden.
//!
//! Sicherheit: nur HTTPS, nur bekannte Download-Server (auch bei Weiterleitungen), Größenlimit,
//! Prüfsumme muss stimmen. Geschrieben wird über `SafeRoot` (keine Symlinks, gehört dem Server).

use crate::server::Manager;
use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::Deserialize;
use sha1::Digest as _;
use std::{sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

/// Download-Server von Modrinth, Hangar (PaperMC), CurseForge und GitHub-Releases.
const ALLOWED: &[&str] = &[
    "cdn.modrinth.com",
    "hangarcdn.papermc.io",
    "edge.forgecdn.net",
    "mediafilez.forgecdn.net",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
const MAX_DEFAULT: u64 = 512 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct FetchReq {
    pub url: String,
    /// Zielordner im Server, z. B. `plugins` oder `mods`
    pub dir: String,
    pub filename: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
}

pub fn host_allowed(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|h| ALLOWED.contains(&h))
        && url.port().is_none()
}

pub fn valid_filename(name: &str) -> bool {
    let ok_chars = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._+- ()".contains(&b));
    (5..=150).contains(&name.len())
        && ok_chars
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && !name.ends_with(' ')
        && !name.contains("  ")
        && (name.ends_with(".jar") || name.ends_with(".zip") || name.ends_with(".mrpack"))
}

fn client() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("NexoraGamePanel-Node/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(900))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() > 5 || !host_allowed(a.url()) {
                    a.stop()
                } else {
                    a.follow()
                }
            }))
            .build()
            .expect("HTTP-Client")
    })
}

impl Manager {
    /// Lädt eine Datei in den Serverordner. Liefert die Größe.
    pub async fn fetch_file(self: &Arc<Self>, id: Uuid, req: FetchReq) -> Result<u64> {
        let url = reqwest::Url::parse(&req.url).context("Adresse ungültig")?;
        if !host_allowed(&url) {
            bail!("Download nur von freigegebenen Servern (Modrinth, Hangar, CurseForge)");
        }
        if !valid_filename(&req.filename) {
            bail!("Dateiname ungültig");
        }
        let dir = crate::files::clean_rel(&req.dir)?;
        let hashes = [&req.sha1, &req.sha256, &req.sha512];
        if hashes.iter().all(|h| h.is_none())
            || hashes
                .iter()
                .filter_map(|h| h.as_ref())
                .any(|h| h.len() > 128 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            bail!("Prüfsumme fehlt");
        }
        let root = self
            .files(id)
            .await
            .ok_or_else(|| anyhow!("Server nicht gefunden oder Installation läuft"))?;

        let resp = client().get(url).send().await.context("Download")?;
        if !resp.status().is_success() {
            bail!("Download-Server antwortet {}", resp.status());
        }
        if !host_allowed(resp.url()) {
            bail!("Weiterleitung auf unbekannten Server");
        }
        let expected = resp.content_length().unwrap_or(0);
        if expected > MAX_DEFAULT {
            bail!("Datei zu groß");
        }
        self.check_space(id, expected).await?;

        let tmp_dir = self.server_dir(id).join("tmp");
        tokio::fs::create_dir_all(&tmp_dir).await?;
        let tmp = tmp_dir.join(Uuid::new_v4().to_string());
        let result = async {
            let mut f = tokio::fs::File::create(&tmp).await?;
            let (mut h1, mut h256, mut h512) =
                (sha1::Sha1::new(), sha2::Sha256::new(), sha2::Sha512::new());
            let mut size = 0u64;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                size += chunk.len() as u64;
                if size > MAX_DEFAULT {
                    bail!("Datei zu groß");
                }
                h1.update(&chunk);
                h256.update(&chunk);
                h512.update(&chunk);
                f.write_all(&chunk).await?;
            }
            f.sync_all().await?;
            let check = |want: &Option<String>, got: String| {
                want.as_ref().is_none_or(|w| w.eq_ignore_ascii_case(&got))
            };
            if !check(&req.sha1, hex::encode(h1.finalize()))
                || !check(&req.sha256, hex::encode(h256.finalize()))
                || !check(&req.sha512, hex::encode(h512.finalize()))
            {
                bail!("Prüfsumme stimmt nicht – Datei verworfen");
            }
            self.check_space(id, size).await?;
            let (tmp2, dir2, name) = (tmp.clone(), dir.clone(), req.filename.clone());
            tokio::task::spawn_blocking(move || -> Result<()> {
                root.mkdir_all(&dir2)?;
                let target = format!("{}/{name}", dir2.display());
                let mut out = root.open_file(
                    &target,
                    crate::files::OpenMode {
                        write: true,
                        create: true,
                        truncate: true,
                        ..Default::default()
                    },
                )?;
                let mut src = std::fs::File::open(&tmp2)?;
                std::io::copy(&mut src, &mut out)?;
                out.sync_all()?;
                Ok(())
            })
            .await??;
            Ok(size)
        }
        .await;
        let _ = tokio::fs::remove_file(&tmp).await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_names() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(host_allowed(&u(
            "https://cdn.modrinth.com/data/abc/versions/1/x.jar"
        )));
        assert!(
            !host_allowed(&u("http://cdn.modrinth.com/x.jar")),
            "nur https"
        );
        assert!(!host_allowed(&u("https://cdn.modrinth.com:8443/x.jar")));
        assert!(!host_allowed(&u("https://evil.example/x.jar")));
        assert!(!host_allowed(&u("https://169.254.169.254/latest")));
        assert!(!host_allowed(&u(
            "https://cdn.modrinth.com.evil.example/x.jar"
        )));
        assert!(
            valid_filename("LuckPerms-Bukkit-5.4.jar")
                && valid_filename("fabric-api-0.100.0+1.21.jar")
        );
        assert!(valid_filename("Chat Reporting Helper.zip") && valid_filename("Mod (Fabric).jar"));
        assert!(
            !valid_filename("../x.jar")
                && !valid_filename("x.sh")
                && !valid_filename(".hidden.jar")
                && !valid_filename(" a.jar")
                && !valid_filename("a/b.jar")
        );
    }
}
