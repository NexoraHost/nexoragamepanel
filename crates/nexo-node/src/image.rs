//! OCI-Image-Puller ohne Docker.
//!
//! Lädt Images direkt aus OCI-/Docker-Registries (ghcr.io, Docker Hub, quay.io …),
//! prüft jede Schicht per SHA-256 und entpackt sie in ein eigenes Verzeichnis.
//! Die Schichten werden später per overlayfs zu einem Root-Dateisystem gestapelt
//! und von allen Servern gemeinsam (read-only) genutzt.

use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use reqwest::{header, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use tokio::{io::AsyncWriteExt, sync::Mutex};

const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, \
application/vnd.docker.distribution.manifest.list.v2+json, \
application/vnd.oci.image.manifest.v1+json, \
application/vnd.docker.distribution.manifest.v2+json";

/// Länge des Kurznamens eines Layer-Verzeichnisses (hält die overlayfs-Mountoptionen kurz).
const SHORT_ID_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub registry: String,
    pub repository: String,
    /// Tag oder Digest (`sha256:…`).
    pub reference: String,
}

impl ImageRef {
    pub fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        if input.is_empty() || input.contains(char::is_whitespace) {
            bail!("ungültige Image-Referenz: {input:?}");
        }
        let (name, reference) = if let Some((n, d)) = input.split_once('@') {
            (n, d.to_string())
        } else {
            match input.rsplit_once(':') {
                // Ein ':' nach dem letzten '/' ist ein Tag, sonst ein Registry-Port.
                Some((n, t)) if !t.contains('/') => (n, t.to_string()),
                _ => (input, "latest".to_string()),
            }
        };
        let (registry, repository) = match name.split_once('/') {
            Some((first, rest))
                if first.contains('.') || first.contains(':') || first == "localhost" =>
            {
                (first.to_string(), rest.to_string())
            }
            _ => ("docker.io".to_string(), name.to_string()),
        };
        let (registry, repository) = if registry == "docker.io" {
            let repo = if repository.contains('/') {
                repository
            } else {
                format!("library/{repository}")
            };
            ("registry-1.docker.io".to_string(), repo)
        } else {
            (registry, repository)
        };
        Ok(Self {
            registry,
            repository,
            reference,
        })
    }

    fn cache_name(&self) -> String {
        format!("{}/{}:{}", self.registry, self.repository, self.reference)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
}

/// Laufzeit-relevante Teile der Image-Konfiguration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImageConfig {
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub entrypoint: Vec<String>,
    #[serde(default)]
    pub cmd: Vec<String>,
    #[serde(default)]
    pub working_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageInfo {
    pub reference: String,
    pub manifest_digest: String,
    /// Layer-Verzeichnisse von unten (Basis) nach oben.
    pub layers: Vec<PathBuf>,
    pub config: ImageConfig,
}

pub struct ImageStore {
    root: PathBuf,
    http: reqwest::Client,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Laden (lesend) und Aufräumen (schreibend) schließen sich aus.
    gc: tokio::sync::RwLock<()>,
}

#[derive(Deserialize)]
struct Descriptor {
    #[serde(rename = "mediaType", default)]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    platform: Option<Platform>,
}

#[derive(Deserialize)]
struct Platform {
    architecture: String,
    os: String,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    manifests: Option<Vec<Descriptor>>,
    #[serde(default)]
    config: Option<Descriptor>,
    #[serde(default)]
    layers: Option<Vec<Descriptor>>,
}

#[derive(Deserialize)]
struct ConfigBlob {
    #[serde(default)]
    config: Option<RawImageConfig>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct RawImageConfig {
    env: Option<Vec<String>>,
    entrypoint: Option<Vec<String>>,
    cmd: Option<Vec<String>>,
    working_dir: Option<String>,
}

fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

impl ImageStore {
    pub fn new(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(root.join("l"))?;
        std::fs::create_dir_all(root.join("meta"))?;
        std::fs::create_dir_all(root.join("tmp"))?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("NexoraGamePanel-Node/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(15))
            // Hängende Registry-Verbindungen nicht ewig offen halten.
            .read_timeout(std::time::Duration::from_secs(60))
            // Weiterleitungen (z. B. zum CDN der Registry) nur über HTTPS.
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.url().scheme() != "https" {
                    a.error("Weiterleitung ohne HTTPS abgelehnt")
                } else if a.previous().len() >= 5 {
                    a.error("zu viele Weiterleitungen")
                } else {
                    a.follow()
                }
            }))
            .build()?;
        Ok(Self {
            root,
            http,
            locks: Mutex::new(HashMap::new()),
            gc: tokio::sync::RwLock::new(()),
        })
    }

    async fn lock_for(&self, key: String) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().await;
        locks.retain(|_, l| Arc::strong_count(l) > 1); // nicht mehr benutzte Sperren aufräumen
        locks.entry(key).or_default().clone()
    }

    /// Liefert ein lokal vorhandenes Image oder lädt es herunter.
    pub async fn ensure(&self, reference: &str) -> Result<ImageInfo> {
        let image = ImageRef::parse(reference)?;
        let _gc = self.gc.read().await;
        let meta_path = self
            .root
            .join("meta")
            .join(format!("{}.json", image.cache_name()));
        let lock = self.lock_for(format!("image:{}", image.cache_name())).await;
        let _guard = lock.lock().await;
        if let Ok(raw) = tokio::fs::read(&meta_path).await {
            if let Ok(info) = serde_json::from_slice::<ImageInfo>(&raw) {
                if info.layers.iter().all(|l| l.is_dir()) {
                    return Ok(info);
                }
            }
        }
        let info = self
            .pull(&image, reference)
            .await
            .with_context(|| format!("Image {reference} laden"))?;
        tokio::fs::write(&meta_path, serde_json::to_vec_pretty(&info)?).await?;
        Ok(info)
    }

    /// Images aufräumen, die kein Server mehr braucht.
    ///
    /// `keep`: Image-Adressen aller Server auf diesem Node (Spiel- und Installations-Image).
    /// Gelöscht wird nur, was länger als `grace` nicht geladen/benutzt wurde; Layer, die noch in
    /// einem Container eingehängt sind, bleiben immer. Rückgabe: (gelöschte Images, freigegebene Bytes).
    pub async fn gc(&self, keep: &[String], grace: std::time::Duration) -> Result<(usize, u64)> {
        let keep: std::collections::HashSet<String> = keep
            .iter()
            .filter_map(|r| ImageRef::parse(r).ok())
            .map(|i| i.cache_name())
            .collect();
        let _gc = self.gc.write().await;
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || gc_blocking(&root, &keep, grace)).await?
    }

    async fn pull(&self, image: &ImageRef, reference: &str) -> Result<ImageInfo> {
        tracing::info!(image = reference, "lade Image");
        let mut auth = RegistryAuth::default();
        let (mut manifest, mut digest) = self
            .fetch_manifest(image, &image.reference, &mut auth)
            .await?;
        tracing::debug!(image = reference, "Manifest geladen");

        if let Some(list) = manifest.manifests.take() {
            let chosen = list
                .into_iter()
                .find(|d| {
                    d.platform
                        .as_ref()
                        .is_some_and(|p| p.os == "linux" && p.architecture == host_arch())
                })
                .ok_or_else(|| anyhow!("kein Image für linux/{} vorhanden", host_arch()))?;
            (manifest, digest) = self
                .fetch_manifest(image, &chosen.digest, &mut auth)
                .await?;
        }

        let config_desc = manifest
            .config
            .ok_or_else(|| anyhow!("Manifest ohne config"))?;
        tracing::debug!(image = reference, "lade Konfiguration");
        let config_raw = self
            .fetch_blob_bytes(image, &config_desc.digest, &mut auth)
            .await?;
        tracing::debug!(image = reference, "Konfiguration geladen");
        let raw = serde_json::from_slice::<ConfigBlob>(&config_raw)?
            .config
            .unwrap_or_default();
        let config = ImageConfig {
            env: raw.env.unwrap_or_default(),
            entrypoint: raw.entrypoint.unwrap_or_default(),
            cmd: raw.cmd.unwrap_or_default(),
            working_dir: raw.working_dir.unwrap_or_default(),
        };

        // Bis zu 3 Layer gleichzeitig laden (Reihenfolge bleibt erhalten).
        let auth_shared = auth.clone();
        let layers: Vec<PathBuf> = futures_util::stream::iter(manifest.layers.unwrap_or_default())
            .map(|layer| {
                let mut auth = auth_shared.clone();
                async move { self.ensure_layer(image, &layer, &mut auth).await }
            })
            .buffered(3)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_>>()?;
        Ok(ImageInfo {
            reference: reference.to_string(),
            manifest_digest: digest,
            layers,
            config,
        })
    }

    async fn ensure_layer(
        &self,
        image: &ImageRef,
        layer: &Descriptor,
        auth: &mut RegistryAuth,
    ) -> Result<PathBuf> {
        let hex = digest_hex(&layer.digest)?;
        let dir = self.root.join("l").join(&hex[..SHORT_ID_LEN]);
        if dir.is_dir() {
            return Ok(dir);
        }
        // Gleicher Layer in zwei Images gleichzeitig: nur einmal laden (sonst Kollision im tmp-Ordner).
        let lock = self.lock_for(format!("layer:{hex}")).await;
        let _guard = lock.lock().await;
        if dir.is_dir() {
            return Ok(dir);
        }
        if layer.size.is_some_and(|s| s > MAX_LAYER_BYTES) {
            bail!("Layer zu groß ({} MB)", layer.size.unwrap_or(0) / 1_048_576);
        }
        tracing::debug!(layer = %hex, "lade Layer");
        let tmp_file = self.root.join("tmp").join(format!("{hex}.blob"));
        self.download_blob(image, &layer.digest, &tmp_file, auth)
            .await?;

        let tmp_dir = self.root.join("tmp").join(format!("{hex}.extract"));
        let media = layer.media_type.clone();
        let (src, dst) = (tmp_file.clone(), tmp_dir.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _ = std::fs::remove_dir_all(&dst);
            std::fs::create_dir_all(&dst)?;
            let file = std::fs::File::open(&src)?;
            let reader: Box<dyn Read> = if media.contains("zstd") {
                Box::new(zstd::stream::read::Decoder::new(file)?)
            } else if media.contains("gzip") || media.is_empty() {
                Box::new(flate2::read::GzDecoder::new(file))
            } else {
                Box::new(file)
            };
            // Schutz vor „Zip-Bomben“: entpackte Größe begrenzen.
            extract_layer(
                Limited {
                    inner: reader,
                    left: MAX_EXTRACTED_BYTES,
                },
                &dst,
            )
        })
        .await??;
        tokio::fs::remove_file(&tmp_file).await.ok();
        tokio::fs::rename(&tmp_dir, &dir).await?;
        Ok(dir)
    }

    async fn authed_get(
        &self,
        url: &str,
        accept: Option<&str>,
        image: &ImageRef,
        auth: &mut RegistryAuth,
    ) -> Result<reqwest::Response> {
        for _ in 0..2 {
            let mut req = self.http.get(url);
            if let Some(a) = accept {
                req = req.header(header::ACCEPT, a);
            }
            if let Some(t) = &auth.token {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await?;
            if resp.status() == StatusCode::UNAUTHORIZED && auth.token.is_none() {
                let challenge = resp
                    .headers()
                    .get(header::WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| anyhow!("Registry verlangt Login ohne WWW-Authenticate"))?
                    .to_string();
                auth.token = Some(self.fetch_token(&challenge, image).await?);
                continue;
            }
            if !resp.status().is_success() {
                bail!("{url}: HTTP {}", resp.status());
            }
            return Ok(resp);
        }
        bail!("{url}: Anmeldung an Registry fehlgeschlagen")
    }

    async fn fetch_token(&self, challenge: &str, image: &ImageRef) -> Result<String> {
        let params = parse_challenge(challenge);
        let realm = params
            .get("realm")
            .ok_or_else(|| anyhow!("Challenge ohne realm"))?;
        let scope = params
            .get("scope")
            .cloned()
            .unwrap_or_else(|| format!("repository:{}:pull", image.repository));
        let mut query = vec![("scope", scope)];
        if let Some(s) = params.get("service") {
            query.push(("service", s.clone()));
        }
        #[derive(Deserialize)]
        struct Tok {
            token: Option<String>,
            access_token: Option<String>,
        }
        if !realm.starts_with("https://") {
            bail!("Registry-Anmeldung nur über HTTPS");
        }
        let tok: Tok = self
            .http
            .get(realm)
            .query(&query)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        tok.token
            .or(tok.access_token)
            .ok_or_else(|| anyhow!("Registry lieferte kein Token"))
    }

    async fn fetch_manifest(
        &self,
        image: &ImageRef,
        reference: &str,
        auth: &mut RegistryAuth,
    ) -> Result<(Manifest, String)> {
        let url = format!(
            "https://{}/v2/{}/manifests/{}",
            image.registry, image.repository, reference
        );
        let resp = self.authed_get(&url, Some(ACCEPT), image, auth).await?;
        let body = read_limited(resp, MAX_META_BYTES).await?;
        let digest = format!("sha256:{}", hex::encode(Sha256::digest(&body)));
        if reference.starts_with("sha256:") && reference != digest {
            bail!("Manifest-Digest stimmt nicht: erwartet {reference}, erhalten {digest}");
        }
        Ok((serde_json::from_slice(&body)?, digest))
    }

    async fn fetch_blob_bytes(
        &self,
        image: &ImageRef,
        digest: &str,
        auth: &mut RegistryAuth,
    ) -> Result<Vec<u8>> {
        let url = format!(
            "https://{}/v2/{}/blobs/{}",
            image.registry, image.repository, digest
        );
        let body = read_limited(
            self.authed_get(&url, None, image, auth).await?,
            MAX_META_BYTES,
        )
        .await?;
        verify_digest(digest, &hex::encode(Sha256::digest(&body)))?;
        Ok(body.to_vec())
    }

    async fn download_blob(
        &self,
        image: &ImageRef,
        digest: &str,
        path: &Path,
        auth: &mut RegistryAuth,
    ) -> Result<()> {
        let url = format!(
            "https://{}/v2/{}/blobs/{}",
            image.registry, image.repository, digest
        );
        let resp = self.authed_get(&url, None, image, auth).await?;
        let mut file = tokio::fs::File::create(path).await?;
        let mut hasher = Sha256::new();
        let mut stream = resp.bytes_stream();
        let mut total: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            total += chunk.len() as u64;
            if total > MAX_LAYER_BYTES {
                drop(file);
                tokio::fs::remove_file(path).await.ok();
                bail!("Layer größer als erlaubt");
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        if let Err(e) = verify_digest(digest, &hex::encode(hasher.finalize())) {
            tokio::fs::remove_file(path).await.ok();
            return Err(e);
        }
        Ok(())
    }
}

/// Grenzen gegen bösartige Registries/Images.
const MAX_META_BYTES: usize = 4 * 1024 * 1024;
const MAX_LAYER_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 64 * 1024 * 1024 * 1024;

async fn read_limited(resp: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    if resp.content_length().is_some_and(|l| l > max as u64) {
        bail!("Antwort der Registry zu groß");
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        out.extend_from_slice(&chunk?);
        if out.len() > max {
            bail!("Antwort der Registry zu groß");
        }
    }
    Ok(out)
}

/// Leser mit Obergrenze (entpackte Bytes).
struct Limited<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| std::io::Error::other("Layer entpackt größer als erlaubt"))?;
        Ok(n)
    }
}

#[derive(Default, Clone)]
struct RegistryAuth {
    token: Option<String>,
}

fn digest_hex(digest: &str) -> Result<String> {
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| anyhow!("nur sha256-Digests werden unterstützt"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("ungültiger Digest {digest}");
    }
    Ok(hex.to_ascii_lowercase())
}

fn verify_digest(expected: &str, actual_hex: &str) -> Result<()> {
    if digest_hex(expected)? != actual_hex {
        bail!("Prüfsumme falsch: erwartet {expected}, erhalten sha256:{actual_hex}");
    }
    Ok(())
}

fn parse_challenge(header: &str) -> HashMap<String, String> {
    let rest = header.trim().strip_prefix("Bearer ").unwrap_or(header);
    let mut out = HashMap::new();
    let mut chars = rest.chars().peekable();
    loop {
        let key: String = chars
            .by_ref()
            .take_while(|c| *c != '=')
            .collect::<String>()
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_string();
        if key.is_empty() {
            break;
        }
        let mut val = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                val.push(c);
            }
            if chars.peek() == Some(&',') {
                chars.next();
            }
        } else {
            val = chars.by_ref().take_while(|c| *c != ',').collect();
        }
        out.insert(key, val);
    }
    out
}

fn safe_rel(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir | Component::RootDir => {}
            _ => bail!("unsicherer Pfad im Layer: {}", path.display()),
        }
    }
    Ok(out)
}

/// Entpackt einen Layer und wandelt OCI-Whiteouts in overlayfs-Whiteouts um.
///
/// Sicherheit: Ein Layer kann Symlinks mit beliebigem Ziel enthalten (z. B. `x -> /etc`).
/// Normale Einträge prüft die tar-Bibliothek selbst; Whiteouts behandeln wir ausschließlich
/// über Datei-Deskriptoren, die per `openat2(RESOLVE_BENEATH)` im Zielordner bleiben – ein
/// präpariertes Image kann so nie etwas außerhalb seines Layer-Ordners löschen oder ändern.
pub fn extract_layer(reader: impl Read, dest: &Path) -> Result<()> {
    use std::os::fd::AsRawFd;

    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_preserve_ownerships(true);
    // Keine xattrs aus Images übernehmen (sonst ließen sich z. B. trusted.overlay.* setzen).
    archive.set_unpack_xattrs(false);
    archive.set_overwrite(true);
    let root = crate::files::SafeRoot::new(dest.to_path_buf(), 0, 0);

    for entry in archive.entries()? {
        let mut entry = entry?;
        let rel = safe_rel(&entry.path()?)?;
        let Some(name) = rel.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let parent_rel = rel.parent().unwrap_or(Path::new("")).to_path_buf();

        if name == ".wh..wh..opq" || name.starts_with(".wh.") {
            root.mkdir_all(&parent_rel)?;
            let dir = root.open_dir(&parent_rel)?;
            if name == ".wh..wh..opq" {
                let rc = unsafe {
                    libc::fsetxattr(
                        dir.as_raw_fd(),
                        c"trusted.overlay.opaque".as_ptr(),
                        b"y".as_ptr().cast(),
                        1,
                        0,
                    )
                };
                if rc != 0 {
                    bail!(
                        "opaque-Markierung fehlgeschlagen: {}",
                        std::io::Error::last_os_error()
                    );
                }
                continue;
            }
            let hidden = &name[".wh.".len()..];
            if hidden.is_empty() || hidden.contains('/') {
                continue;
            }
            let c = std::ffi::CString::new(hidden)?;
            if unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0) } != 0 {
                match std::io::Error::last_os_error().raw_os_error() {
                    Some(libc::ENOENT) => {}
                    // Verzeichnis: std::fs::remove_dir_all folgt keinen Symlinks.
                    Some(libc::EISDIR) => std::fs::remove_dir_all(format!(
                        "/proc/self/fd/{}/{hidden}",
                        dir.as_raw_fd()
                    ))?,
                    _ => bail!("Whiteout vorbereiten: {}", std::io::Error::last_os_error()),
                }
            }
            if unsafe { libc::mknodat(dir.as_raw_fd(), c.as_ptr(), libc::S_IFCHR, 0) } != 0 {
                bail!(
                    "Whiteout fehlgeschlagen: {}",
                    std::io::Error::last_os_error()
                );
            }
            continue;
        }
        entry.unpack_in(dest)?;
    }
    Ok(())
}

fn older_than(path: &Path, grace: std::time::Duration) -> bool {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > grace)
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                use std::os::unix::fs::MetadataExt;
                total += m.blocks() * 512;
            }
        }
    }
    total
}

/// Layer-Verzeichnisse, die gerade in einem Overlay (laufender Container) stecken.
fn mounted_layers(layer_root: &Path) -> std::collections::HashSet<PathBuf> {
    let prefix = layer_root.to_string_lossy().to_string();
    let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    info.split(|c: char| c == ',' || c == ':' || c.is_whitespace())
        .map(|p| p.trim_start_matches("lowerdir="))
        .filter(|p| p.starts_with(&prefix))
        .map(|p| {
            // nur das Verzeichnis direkt unter l/ zählt
            let rest = &p[prefix.len()..].trim_start_matches('/');
            layer_root.join(rest.split('/').next().unwrap_or_default())
        })
        .collect()
}

fn gc_blocking(
    root: &Path,
    keep: &std::collections::HashSet<String>,
    grace: std::time::Duration,
) -> Result<(usize, u64)> {
    let layer_root = root.join("l");
    let mut removed = 0;
    let mut used: std::collections::HashSet<PathBuf> = mounted_layers(&layer_root);
    for e in std::fs::read_dir(root.join("meta"))?.flatten() {
        let path = e.path();
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let info = std::fs::read(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<ImageInfo>(&raw).ok());
        if keep.contains(&name) || !older_than(&path, grace) {
            if let Some(info) = info {
                used.extend(info.layers);
            }
            continue;
        }
        std::fs::remove_file(&path)?;
        removed += 1;
    }
    let mut freed = 0;
    for e in std::fs::read_dir(&layer_root)?.flatten() {
        let path = e.path();
        if used.contains(&path) || !older_than(&path, grace) {
            continue;
        }
        let size = dir_size(&path);
        if std::fs::remove_dir_all(&path).is_ok() {
            freed += size;
        }
    }
    // Reste abgebrochener Downloads.
    for e in std::fs::read_dir(root.join("tmp"))?.flatten() {
        let path = e.path();
        if older_than(&path, std::time::Duration::from_secs(24 * 3600)) {
            let size = if path.is_dir() {
                dir_size(&path)
            } else {
                path.metadata().map(|m| m.len()).unwrap_or(0)
            };
            let ok = if path.is_dir() {
                std::fs::remove_dir_all(&path).is_ok()
            } else {
                std::fs::remove_file(&path).is_ok()
            };
            if ok {
                freed += size;
            }
        }
    }
    Ok((removed, freed))
}

#[cfg(test)]
mod tests {

    #[test]
    fn gc_removes_only_unused_images() {
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["l", "meta", "tmp"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let layer = |n: &str| {
            let p = root.join("l").join(n);
            std::fs::create_dir_all(p.join("usr")).unwrap();
            std::fs::write(p.join("usr/data"), vec![0u8; 8192]).unwrap();
            p
        };
        let (shared, used_only, old_only) = (layer("shared"), layer("usedonly"), layer("oldonly"));
        let meta = |name: &str, layers: Vec<PathBuf>| {
            let info = ImageInfo {
                reference: name.into(),
                manifest_digest: String::new(),
                layers,
                config: ImageConfig::default(),
            };
            std::fs::write(
                root.join("meta").join(format!("{name}.json")),
                serde_json::to_vec(&info).unwrap(),
            )
            .unwrap();
        };
        meta("used", vec![shared.clone(), used_only.clone()]);
        meta("old", vec![shared.clone(), old_only.clone()]);
        let keep: std::collections::HashSet<String> = ["used".to_string()].into();
        // Frisch geladen: nichts löschen (Schonfrist).
        assert_eq!(
            gc_blocking(root, &keep, Duration::from_secs(3600))
                .unwrap()
                .0,
            0
        );
        std::thread::sleep(Duration::from_millis(20));
        let (n, freed) = gc_blocking(root, &keep, Duration::from_millis(1)).unwrap();
        assert_eq!(n, 1);
        assert!(freed >= 8192);
        assert!(
            shared.is_dir() && used_only.is_dir(),
            "benutzte Layer bleiben"
        );
        assert!(!old_only.exists(), "ungenutzter Layer weg");
        assert!(root.join("meta/used.json").exists() && !root.join("meta/old.json").exists());
    }

    use super::*;

    #[test]
    fn parses_references() {
        let r = ImageRef::parse("ghcr.io/pterodactyl/yolks:java_21").unwrap();
        assert_eq!(
            (
                r.registry.as_str(),
                r.repository.as_str(),
                r.reference.as_str()
            ),
            ("ghcr.io", "pterodactyl/yolks", "java_21")
        );
        let r = ImageRef::parse("alpine").unwrap();
        assert_eq!(
            (
                r.registry.as_str(),
                r.repository.as_str(),
                r.reference.as_str()
            ),
            ("registry-1.docker.io", "library/alpine", "latest")
        );
        let r = ImageRef::parse("localhost:5000/team/img").unwrap();
        assert_eq!(
            (
                r.registry.as_str(),
                r.repository.as_str(),
                r.reference.as_str()
            ),
            ("localhost:5000", "team/img", "latest")
        );
        let r = ImageRef::parse("quay.io/a/b@sha256:abc").unwrap();
        assert_eq!(r.reference, "sha256:abc");
        assert!(ImageRef::parse("bad name").is_err());
    }

    #[test]
    fn parses_challenge() {
        let c = parse_challenge(
            r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:a/b:pull""#,
        );
        assert_eq!(c["realm"], "https://ghcr.io/token");
        assert_eq!(c["service"], "ghcr.io");
        assert_eq!(c["scope"], "repository:a/b:pull");
    }

    #[test]
    fn whiteout_through_symlink_stays_inside() {
        // Layer: x -> <Opferordner>, dann x/.wh.wichtig und x/.wh..wh..opq
        let base = std::env::temp_dir().join(format!("nf-wh-{}", std::process::id()));
        let (dest, victim) = (base.join("layer"), base.join("opfer"));
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(victim.join("wichtig")).unwrap();
        std::fs::write(victim.join("wichtig/daten"), "x").unwrap();
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        b.append_link(&mut h, "x", &victim).unwrap();
        for p in ["x/.wh.wichtig", "x/.wh..wh..opq"] {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            b.append_data(&mut h, p, &[][..]).unwrap();
        }
        let res = extract_layer(&b.into_inner().unwrap()[..], &dest);
        assert!(
            res.is_err(),
            "Whiteout hinter Symlink muss abgelehnt werden"
        );
        assert!(
            victim.join("wichtig/daten").exists(),
            "Opferdatei darf nicht gelöscht sein"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_path_traversal() {
        assert!(safe_rel(Path::new("../etc/passwd")).is_err());
        assert_eq!(
            safe_rel(Path::new("./usr/bin")).unwrap(),
            PathBuf::from("usr/bin")
        );
    }
}
