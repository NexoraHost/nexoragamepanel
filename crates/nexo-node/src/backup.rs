//! Backups der Serverdateien (tar + zstd, ältere tar.gz). Die Datei heißt intern weiter
//! `<id>.tar.gz`; das Format steht in der Info (`format`) und wird beim Lesen ohnehin erkannt.
//!
//! zstd packt mit mehreren Kernen (höchstens die Hälfte, niedrige Priorität) – gemessen rund 30×
//! schneller als gzip bei kleineren Archiven; Wiederherstellen etwa 4× schneller.
//!
//! Sicherheit: `tar` läuft immer mit der UID des Servers, nie als root. Symlinks, die ein Kunde
//! im Serverordner anlegt, führen so höchstens zu Dateien, die dieser Benutzer ohnehin lesen bzw.
//! schreiben darf. Die Archive liegen außerhalb des Serverordners (Kunde kann sie nicht verändern)
//! und zählen nicht zum Speicherplatz des Servers.

use crate::server::{Manager, Server, State};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};
use uuid::Uuid;

const BACKUP_TIMEOUT: Duration = Duration::from_secs(3 * 60 * 60);
/// Reserve, die auf dem Node frei bleiben muss (zusätzlich zur Größe des Serverordners).
const RESERVE: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct CreateBackup {
    pub id: Uuid,
    /// Auszuschließende Dateien/Ordner (tar-Muster, z. B. `logs` oder `*.log`).
    #[serde(default)]
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupInfo {
    pub id: Uuid,
    /// running | ok | failed
    pub state: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub finished_at: Option<i64>,
    /// Hochladen in den externen Speicher (vom Panel angestoßen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<UploadInfo>,
    /// Nur vorübergehend hier (Umzug): wird nach dem Entpacken nicht mehr gebraucht.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub temp: bool,
    /// Archiv liegt auf diesem Node (sonst nur extern).
    #[serde(default)]
    pub local: bool,
    /// Kompression: zstd (neu) oder gzip (ältere Backups, Nodes ohne zstd).
    #[serde(default = "gzip")]
    pub format: String,
}

fn gzip() -> String {
    "gzip".into()
}

/// Nie mitsichern: Download-Zwischenstände, die SteamCMD bzw. der Workshop bei Bedarf selbst neu
/// laden (SteamCMD-Paketcache allein rund 40 MB je Steam-Server und Backup).
const ALWAYS_EXCLUDED: &[&str] = &["steamcmd/package", ".nexo-workshop", "steamapps/downloading", "steamapps/temp"];

/// zstd vorhanden? (Installer installiert es; ältere Nodes fallen auf gzip zurück.)
fn zstd_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| Path::new("/usr/bin/zstd").exists())
}

/// Packen: zstd mit höchstens der Hälfte der Kerne (Spiele laufen weiter), sonst gzip.
fn compress_arg() -> (String, &'static str) {
    if zstd_available() {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get() / 2)
            .clamp(1, 8);
        (
            format!("--use-compress-program=zstd -T{threads} -3 -q"),
            "zstd",
        )
    } else {
        ("--gzip".into(), "gzip")
    }
}

/// Format eines Archivs an den ersten Bytes erkennen (z. B. von einem anderen Node übernommen).
async fn detect_format(path: &Path) -> String {
    let mut magic = [0u8; 4];
    let ok = match tokio::fs::File::open(path).await {
        Ok(mut f) => f.read_exact(&mut magic).await.is_ok(),
        Err(_) => false,
    };
    if ok && magic == [0x28, 0xb5, 0x2f, 0xfd] {
        "zstd".into()
    } else {
        gzip()
    }
}

/// Entpacken: `zstd -d` erkennt zstd und gzip selbst – so gehen alte und neue Backups.
fn decompress_arg() -> &'static str {
    if zstd_available() {
        "--use-compress-program=zstd -q"
    } else {
        "--gzip"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadInfo {
    /// running | ok | failed
    pub state: String,
    #[serde(default)]
    pub etags: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UploadReq {
    pub part_size: u64,
    /// Vorab signierte PUT-Links, einer pro Teil (in Reihenfolge).
    pub parts: Vec<String>,
    /// Backup-Schlüssel (hex): Archiv wird beim Hochladen verschlüsselt (Format NXBK1).
    /// Der Node speichert ihn nicht.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ContentEntry {
    pub name: String,
    pub dir: bool,
}

/// Pfad im Serverordner für tar-Muster/Wiederherstellung: relativ, ohne `..`, nicht mit `-`.
fn valid_pattern(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 200
        && !p.starts_with('-')
        && !p.starts_with('/')
        && !p.split('/').any(|c| c == "..")
        && !p.chars().any(|c| c.is_control())
}

/// Wiederherstellbar sind ganze Einträge der obersten Ebene (z. B. `world`, `plugins`, `server.properties`).
fn valid_top_level(p: &str) -> bool {
    valid_pattern(p) && !p.contains('/') && !p.contains(['*', '?', '[', '\\']) && p != "."
}

fn tar_cmd(uid: u32) -> Command {
    let mut cmd = Command::new("/usr/bin/nice");
    cmd.arg("-n").arg("10").arg("tar");
    cmd.uid(uid)
        .gid(uid)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Halbfertige Archive (Node-Absturz/Neustart mitten im Backup oder Empfang) entfernen.
/// Beim Start des Nodes läuft noch nichts – jede `.part`-Datei ist ein Überbleibsel.
pub fn remove_stale_parts(servers_dir: &Path) -> u64 {
    let mut freed = 0;
    for server in std::fs::read_dir(servers_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        for f in std::fs::read_dir(server.path().join("backups"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = f.path();
            if path.extension().is_some_and(|e| e == "part")
                && f.file_type().is_ok_and(|t| t.is_file())
            {
                let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                if std::fs::remove_file(&path).is_ok() {
                    freed += len;
                }
            }
        }
    }
    freed
}

/// Freier Platz (Bytes) im Dateisystem eines Pfads.
pub(crate) fn free_space(path: &Path) -> Result<u64> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

impl Manager {
    fn backup_dir(&self, id: Uuid) -> PathBuf {
        self.server_dir(id).join("backups")
    }

    fn archive(&self, id: Uuid, bid: Uuid) -> PathBuf {
        self.backup_dir(id).join(format!("{bid}.tar.gz"))
    }

    async fn write_info(&self, id: Uuid, info: &BackupInfo) -> Result<()> {
        let path = self.backup_dir(id).join(format!("{}.json", info.id));
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec(info)?).await?;
        tokio::fs::rename(&tmp, &path).await?;
        Ok(())
    }

    async fn read_info(&self, id: Uuid, bid: Uuid) -> Option<BackupInfo> {
        let raw = tokio::fs::read(self.backup_dir(id).join(format!("{bid}.json")))
            .await
            .ok()?;
        serde_json::from_slice(&raw).ok()
    }

    fn busy(&self, id: Uuid) -> bool {
        self.backup_busy.lock().unwrap().contains(&id)
    }

    /// Alle Backups eines Servers. Ein „laufendes“ Backup ohne aktiven Vorgang (Node-Neustart) gilt als fehlgeschlagen.
    pub async fn backups(&self, id: Uuid) -> Result<Vec<BackupInfo>> {
        let mut out = Vec::new();
        let Ok(mut rd) = tokio::fs::read_dir(self.backup_dir(id)).await else {
            return Ok(out);
        };
        while let Some(e) = rd.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(bid) = name
                .strip_suffix(".json")
                .and_then(|b| b.parse::<Uuid>().ok())
            else {
                continue;
            };
            if let Some(mut info) = self.read_info(id, bid).await {
                // Ein Backup schreibt erst sein Ergebnis und gibt dann frei: Ist nichts mehr belegt,
                // noch einmal lesen – war es eben fertig, steht das Ergebnis jetzt in der Datei.
                if info.state == "running" && !self.busy(id) {
                    info = self.read_info(id, bid).await.unwrap_or(info);
                    if info.state == "running" {
                        info.state = "failed".into();
                        info.error = Some("abgebrochen (Node wurde neu gestartet)".into());
                    }
                }
                info.local = tokio::fs::try_exists(self.archive(id, bid))
                    .await
                    .unwrap_or(false);
                if info.upload.as_ref().is_some_and(|u| u.state == "running")
                    && !self.uploading.lock().unwrap().contains(&bid)
                {
                    info.upload = Some(UploadInfo {
                        state: "failed".into(),
                        etags: vec![],
                        error: Some("abgebrochen (Node wurde neu gestartet)".into()),
                    });
                }
                out.push(info);
            }
        }
        Ok(out)
    }

    /// Startet ein Backup im Hintergrund.
    pub async fn start_backup(
        self: &Arc<Self>,
        server: Arc<Server>,
        req: CreateBackup,
    ) -> Result<()> {
        self.prepare_backup(&server, &req).await?;
        let mgr = self.clone();
        tokio::spawn(async move {
            // Viele Kunden planen ihre Backups nachts zur gleichen Zeit: höchstens wenige
            // gleichzeitig packen, der Rest wartet (Status bleibt „läuft“).
            let _slot = BACKUP_SLOTS.acquire().await;
            mgr.finish_backup(&server, req).await;
        });
        Ok(())
    }

    /// Prüft und reserviert; danach muss `finish_backup` laufen.
    async fn prepare_backup(&self, server: &Server, req: &CreateBackup) -> Result<()> {
        if req.ignore.len() > 50 || !req.ignore.iter().all(|p| valid_pattern(p)) {
            bail!("Ausnahmen: höchstens 50 relative Pfade ohne „..“");
        }
        let dir = self.backup_dir(server.id);
        tokio::fs::create_dir_all(&dir).await?;
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).await?;
        }
        let needed = server.disk_used() + RESERVE;
        let free = free_space(&dir)?;
        if free < needed {
            bail!(
                "Zu wenig Speicher auf dem Node für ein Backup ({} MB frei, {} MB nötig)",
                free >> 20,
                needed >> 20
            );
        }
        if !self.backup_busy.lock().unwrap().insert(server.id) {
            bail!("Für diesen Server läuft bereits ein Backup oder eine Wiederherstellung");
        }
        let info = BackupInfo {
            id: req.id,
            state: "running".into(),
            size_bytes: 0,
            error: None,
            finished_at: None,
            upload: None,
            local: false,
            format: compress_arg().1.into(),
            temp: false,
        };
        if let Err(e) = self.write_info(server.id, &info).await {
            self.backup_busy.lock().unwrap().remove(&server.id);
            return Err(e);
        }
        Ok(())
    }

    async fn finish_backup(&self, server: &Server, req: CreateBackup) -> Option<String> {
        let result = tokio::time::timeout(BACKUP_TIMEOUT, self.run_backup(server, &req))
            .await
            .unwrap_or_else(|_| Err(anyhow!("dauerte zu lange")));
        let info = match &result {
            Ok((size, format)) => BackupInfo {
                id: req.id,
                state: "ok".into(),
                size_bytes: *size,
                error: None,
                finished_at: Some(now()),
                upload: None,
                local: true,
                format: (*format).into(),
                temp: false,
            },
            Err(e) => {
                let _ =
                    tokio::fs::remove_file(self.archive(server.id, req.id).with_extension("part"))
                        .await;
                BackupInfo {
                    id: req.id,
                    state: "failed".into(),
                    size_bytes: 0,
                    error: Some(format!("{e:#}")),
                    finished_at: Some(now()),
                    upload: None,
                    local: false,
                    format: gzip(),
                    temp: false,
                }
            }
        };
        let _ = self.write_info(server.id, &info).await;
        self.backup_busy.lock().unwrap().remove(&server.id);
        info.error
    }

    async fn run_backup(&self, server: &Server, req: &CreateBackup) -> Result<(u64, &'static str)> {
        let uid = server.with_spec(|s| s.uid).await;
        let vol = self.volume_dir(server.id);
        let target = self.archive(server.id, req.id);
        let part = target.with_extension("part");
        let mut cmd = tar_cmd(uid);
        let (compress, format) = compress_arg();
        cmd.arg("--create")
            .arg(compress)
            .arg("--file=-")
            .arg("--directory")
            .arg(&vol);
        cmd.args([
            "--warning=no-file-changed",
            "--warning=no-file-removed",
            "--warning=no-file-shrank",
            "--warning=no-file-ignored",
        ]);
        for p in req.ignore.iter().map(String::as_str).chain(ALWAYS_EXCLUDED.iter().copied()) {
            cmd.arg(format!("--exclude=./{}", p.trim_start_matches("./")));
        }
        cmd.arg(".").stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().context("tar starten")?;
        let mut out = child.stdout.take().unwrap();
        let mut err = child.stderr.take().unwrap();
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)
            .await?;
        let errs = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = (&mut err).take(16 * 1024).read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        tokio::io::copy(&mut out, &mut file).await?;
        file.sync_all().await?;
        // Das Archiv braucht danach niemand im RAM – nicht im Datei-Cache behalten.
        crate::cache::forget(&file);
        let status = child.wait().await?;
        let stderr = errs.await.unwrap_or_default();
        // 0 = ok, 1 = Dateien haben sich beim Lesen geändert (Server läuft) – beides brauchbar.
        if !matches!(status.code(), Some(0 | 1)) {
            let last = stderr
                .lines()
                .rev()
                .find(|l| !l.contains("Exiting with failure"))
                .unwrap_or("unbekannter Fehler");
            bail!("tar: {}", last.trim_start_matches("tar: "));
        }
        tokio::fs::rename(&part, &target).await?;
        Ok((tokio::fs::metadata(&target).await?.len(), format))
    }

    /// Backup vor einer Neuinstallation (läuft im Installationsablauf, nicht im Hintergrund).
    pub async fn backup_now(&self, server: &Server, bid: Uuid) -> Result<()> {
        let req = CreateBackup {
            id: bid,
            ignore: vec![],
        };
        self.prepare_backup(server, &req).await?;
        match self.finish_backup(server, req).await {
            None => Ok(()),
            Some(e) => bail!(e),
        }
    }

    /// Archiv von außen annehmen (Umzug von einem anderen Node, vom Panel weitergereicht).
    pub async fn receive_backup(
        &self,
        id: Uuid,
        bid: Uuid,
        body: axum::body::Body,
        temp: bool,
    ) -> Result<u64> {
        let dir = self.backup_dir(id);
        tokio::fs::create_dir_all(&dir).await?;
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).await?;
        }
        let target = self.archive(id, bid);
        let part = target.with_extension("part");
        let result = async {
            use tokio::io::AsyncWriteExt;
            let mut f = tokio::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&part)
                .await?;
            let mut stream = body.into_data_stream();
            let mut size = 0u64;
            while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
                let chunk = chunk.map_err(|e| anyhow!(e))?;
                size += chunk.len() as u64;
                f.write_all(&chunk).await?;
            }
            f.sync_all().await?;
            crate::cache::forget(&f);
            anyhow::ensure!(size > 0, "leeres Archiv");
            tokio::fs::rename(&part, &target).await?;
            anyhow::Ok(size)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
            return result;
        }
        let size = result?;
        let format = detect_format(&target).await;
        self.write_info(
            id,
            &BackupInfo {
                id: bid,
                state: "ok".into(),
                size_bytes: size,
                error: None,
                finished_at: Some(now()),
                upload: None,
                local: true,
                format,
                temp,
            },
        )
        .await?;
        Ok(size)
    }

    pub async fn delete_backup(&self, id: Uuid, bid: Uuid) -> Result<()> {
        if self
            .read_info(id, bid)
            .await
            .is_some_and(|i| i.state == "running")
            && self.busy(id)
        {
            bail!("Backup läuft noch");
        }
        self.remove_archive_files(id, bid).await;
        Ok(())
    }

    /// Archiv, Info und ggf. halbfertige Datei eines Backups entfernen.
    async fn remove_archive_files(&self, id: Uuid, bid: Uuid) {
        for ext in ["tar.gz", "json", "tar.part", "part"] {
            let _ = tokio::fs::remove_file(self.backup_dir(id).join(format!("{bid}.{ext}"))).await;
        }
    }

    /// Pfad eines fertigen Archivs (für Download).
    pub async fn backup_file(&self, id: Uuid, bid: Uuid) -> Result<PathBuf> {
        match self.read_info(id, bid).await {
            Some(i) if i.state == "ok" => Ok(self.archive(id, bid)),
            Some(_) => bail!("Backup ist nicht fertig"),
            None => bail!("Backup nicht gefunden"),
        }
    }

    /// In den externen Speicher hochladen (Teile nacheinander über vorab signierte Links).
    pub async fn start_upload(self: &Arc<Self>, id: Uuid, bid: Uuid, req: UploadReq) -> Result<()> {
        let file = self.backup_file(id, bid).await?;
        if req.parts.is_empty() || req.parts.len() > 10_000 || req.part_size < 5 * 1024 * 1024 {
            bail!("ungültiger Upload-Auftrag");
        }
        if req
            .parts
            .iter()
            .any(|u| !(u.starts_with("https://") || u.starts_with("http://")) || u.len() > 4096)
        {
            bail!("ungültige Upload-Adresse");
        }
        let key = req
            .key
            .as_deref()
            .map(nexo_common::backupcrypt::key_from_hex)
            .transpose()?;
        let plain_len = tokio::fs::metadata(&file).await?.len();
        let len = if key.is_some() {
            nexo_common::backupcrypt::sealed_len(plain_len)
        } else {
            plain_len
        };
        if (req.parts.len() as u64 - 1) * req.part_size >= len.max(1)
            || req.parts.len() as u64 * req.part_size < len
        {
            bail!("Teile passen nicht zur Dateigröße");
        }
        if !self.uploading.lock().unwrap().insert(bid) {
            bail!("Upload läuft bereits");
        }
        self.set_upload(
            id,
            bid,
            UploadInfo {
                state: "running".into(),
                etags: vec![],
                error: None,
            },
        )
        .await?;
        let mgr = self.clone();
        tokio::spawn(async move {
            let res = upload_parts(&file, len, plain_len, key, &req).await;
            let info = match res {
                Ok(etags) => UploadInfo {
                    state: "ok".into(),
                    etags,
                    error: None,
                },
                Err(e) => UploadInfo {
                    state: "failed".into(),
                    etags: vec![],
                    error: Some(format!("{e:#}")),
                },
            };
            let _ = mgr.set_upload(id, bid, info).await;
            mgr.uploading.lock().unwrap().remove(&bid);
        });
        Ok(())
    }

    async fn set_upload(&self, id: Uuid, bid: Uuid, upload: UploadInfo) -> Result<()> {
        let mut info = self
            .read_info(id, bid)
            .await
            .ok_or_else(|| anyhow!("Backup nicht gefunden"))?;
        info.upload = Some(upload);
        self.write_info(id, &info).await
    }

    /// Lokale Kopie löschen (liegt nur noch im externen Speicher).
    pub async fn drop_local(&self, id: Uuid, bid: Uuid) -> Result<()> {
        if self.uploading.lock().unwrap().contains(&bid) {
            bail!("Upload läuft noch");
        }
        let _ = tokio::fs::remove_file(self.archive(id, bid)).await;
        Ok(())
    }

    /// Einträge der obersten Ebene im Archiv (für „nur bestimmte Ordner wiederherstellen“).
    /// `url`: Archiv liegt nur extern – direkt aus dem Speicher lesen.
    pub async fn backup_contents(
        &self,
        server: &Server,
        bid: Uuid,
        url: Option<String>,
        key: Option<String>,
    ) -> Result<Vec<ContentEntry>> {
        let key = key
            .as_deref()
            .map(nexo_common::backupcrypt::key_from_hex)
            .transpose()?;
        let uid = server.with_spec(|s| s.uid).await;
        let mut cmd = tar_cmd(uid);
        cmd.arg("--list")
            .arg(decompress_arg())
            .arg("--file=-")
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let feeder = match url {
            Some(u) => {
                cmd.stdin(Stdio::piped());
                Some(u)
            }
            None => {
                let file = self.backup_file(server.id, bid).await?;
                cmd.stdin(Stdio::from(std::fs::File::open(&file)?));
                None
            }
        };
        let mut child = cmd.spawn()?;
        if let Some(u) = feeder {
            let stdin = child.stdin.take().unwrap();
            tokio::spawn(async move {
                let _ = stream_url_into(&u, stdin, key).await;
            });
        }
        let mut out = child.stdout.take().unwrap();
        let mut entries: std::collections::BTreeMap<String, bool> = Default::default();
        let mut buf = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = out.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                let rel = line.trim_start_matches("./");
                if rel.is_empty() {
                    continue;
                }
                let (top, rest) = rel.split_once('/').unwrap_or((rel, ""));
                let dir = !rest.is_empty() || rel.ends_with('/');
                if entries.len() < 1000 || entries.contains_key(top) {
                    *entries.entry(top.to_string()).or_default() |= dir;
                }
            }
        }
        let _ = child.wait().await;
        Ok(entries
            .into_iter()
            .map(|(name, dir)| ContentEntry { name, dir })
            .collect())
    }

    /// Stellt ein Backup wieder her: alles (Serverordner wird vorher geleert) oder nur einzelne
    /// Einträge der obersten Ebene. Der Server muss gestoppt sein.
    pub async fn restore_backup(
        self: &Arc<Self>,
        server: Arc<Server>,
        bid: Uuid,
        paths: Vec<String>,
        url: Option<String>,
        key: Option<String>,
        discard: bool,
    ) -> Result<()> {
        let key = key
            .as_deref()
            .map(nexo_common::backupcrypt::key_from_hex)
            .transpose()?;
        if paths.len() > 200 || !paths.iter().all(|p| valid_top_level(p)) {
            bail!("Ungültige Auswahl zum Wiederherstellen");
        }
        if url.as_deref().is_some_and(|u| {
            !(u.starts_with("https://") || u.starts_with("http://")) || u.len() > 4096
        }) {
            bail!("ungültige Adresse");
        }
        let source = match url {
            Some(u) => Source::Url(u, key),
            None => Source::File(self.backup_file(server.id, bid).await?),
        };
        if server.state() != State::Offline {
            bail!("Bitte den Server zuerst stoppen");
        }
        if !self.backup_busy.lock().unwrap().insert(server.id) {
            bail!("Für diesen Server läuft bereits ein Backup oder eine Wiederherstellung");
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            let _lock = server.power.lock().await;
            if server.state() != State::Offline {
                server.daemon_msg("Wiederherstellung abgebrochen: Server läuft");
            } else {
                // „Installing“ sperrt Start, Dateimanager und SFTP während der Wiederherstellung.
                server.set_state(State::Installing);
                server.daemon_msg(if paths.is_empty() {
                    "Backup wird wiederhergestellt …".to_string()
                } else {
                    format!("Stelle wieder her: {}", paths.join(", "))
                });
                match mgr.run_restore(&server, &source, &paths).await {
                    Ok(()) => server.daemon_msg("Backup wiederhergestellt"),
                    Err(e) => server.daemon_msg(format!("Wiederherstellung fehlgeschlagen: {e:#}")),
                }
                // Umzugs-Archiv: hat seinen Zweck erfüllt (oder ist unbrauchbar) – Platz sofort freigeben.
                if discard && matches!(source, Source::File(_)) {
                    mgr.remove_archive_files(server.id, bid).await;
                }
                server.set_state(State::Offline);
                mgr.measure_disk(&server).await;
            }
            mgr.backup_busy.lock().unwrap().remove(&server.id);
        });
        Ok(())
    }

    async fn run_restore(&self, server: &Server, source: &Source, paths: &[String]) -> Result<()> {
        let spec = server.spec().await;
        let root = self.safe_root(&spec);
        let targets: Vec<String> = if paths.is_empty() {
            let r = root.clone();
            tokio::task::spawn_blocking(move || r.list(""))
                .await??
                .into_iter()
                .map(|e| e.name)
                .collect()
        } else {
            paths.to_vec()
        };
        // Verschlüsselte Backups erst vollständig prüfen: ein beschädigtes Backup darf die
        // aktuellen Dateien nicht löschen, bevor der Fehler auffällt.
        if let Source::Url(u, Some(key)) = source {
            server.daemon_msg("Prüfe Backup aus dem externen Speicher …");
            verify_url(u, *key).await.context("Backup prüfen")?;
        }
        // Vorher löschen (ohne Symlinks zu folgen) – sonst blieben neuere Dateien zurück.
        let r = root.clone();
        tokio::task::spawn_blocking(move || {
            for t in &targets {
                match r.delete(t) {
                    Ok(()) => {}
                    Err(e)
                        if e.chain().any(|c| {
                            c.downcast_ref::<std::io::Error>()
                                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
                        }) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })
        .await??;
        let mut cmd = tar_cmd(spec.uid);
        cmd.arg("--extract")
            .arg(decompress_arg())
            .arg("--file=-")
            .arg("--directory")
            .arg(self.volume_dir(spec.id));
        cmd.args([
            "--no-same-owner",
            "--no-overwrite-dir",
            "--delay-directory-restore",
        ]);
        match source {
            Source::File(f) => cmd.stdin(Stdio::from(std::fs::File::open(f)?)),
            Source::Url(..) => cmd.stdin(Stdio::piped()),
        };
        cmd.stdout(Stdio::null()).stderr(Stdio::piped());
        if !paths.is_empty() {
            cmd.arg("--");
            for p in paths {
                cmd.arg(format!("./{p}"));
            }
        }
        let mut child = cmd.spawn()?;
        let feeder = match source {
            Source::Url(u, key) => {
                let (u, key, stdin) = (u.clone(), *key, child.stdin.take().unwrap());
                Some(tokio::spawn(async move {
                    stream_url_into(&u, stdin, key).await
                }))
            }
            Source::File(_) => None,
        };
        let out = tokio::time::timeout(BACKUP_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| anyhow!("dauerte zu lange"))??;
        if let Some(f) = feeder {
            f.await
                .map_err(|e| anyhow!(e))?
                .context("Backup aus dem externen Speicher laden")?;
        }
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let last = err
                .lines()
                .rev()
                .find(|l| !l.contains("Exiting with failure"))
                .unwrap_or("unbekannter Fehler")
                .to_string();
            bail!("tar: {}", last.trim_start_matches("tar: "));
        }
        Ok(())
    }
}

enum Source {
    File(PathBuf),
    Url(String, Option<nexo_common::backupcrypt::Key>),
}

fn http() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("HTTP-Client")
    })
}

/// Archiv aus dem externen Speicher direkt in tar schreiben (keine Kopie auf der Platte nötig);
/// verschlüsselte Archive werden dabei entschlüsselt und geprüft.
async fn stream_url_into(
    url: &str,
    mut stdin: tokio::process::ChildStdin,
    key: Option<nexo_common::backupcrypt::Key>,
) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let resp = http().get(url).timeout(BACKUP_TIMEOUT).send().await?;
    if !resp.status().is_success() {
        bail!("Speicher antwortet {}", resp.status());
    }
    let mut stream = resp.bytes_stream();
    let mut opener = key.map(nexo_common::backupcrypt::Opener::new);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        match opener.as_mut() {
            Some(o) => stdin.write_all(&o.push(&chunk)?).await?,
            None => stdin.write_all(&chunk).await?,
        }
    }
    if let Some(o) = opener {
        stdin.write_all(&o.finish()?).await?;
    }
    stdin.shutdown().await?;
    Ok(())
}

/// Verschlüsseltes Archiv aus dem Speicher vollständig lesen und prüfen, ohne etwas zu schreiben.
async fn verify_url(url: &str, key: nexo_common::backupcrypt::Key) -> Result<()> {
    use futures_util::StreamExt;
    let resp = http().get(url).timeout(BACKUP_TIMEOUT).send().await?;
    if !resp.status().is_success() {
        bail!("Speicher antwortet {}", resp.status());
    }
    let mut stream = resp.bytes_stream();
    let mut opener = nexo_common::backupcrypt::Opener::new(key);
    while let Some(chunk) = stream.next().await {
        opener.push(&chunk?)?;
    }
    opener.finish()?;
    Ok(())
}

/// Datei in Teilen hochladen (je Teil bis zu 3 Versuche); liefert die ETags in Reihenfolge.
async fn upload_parts(
    file: &Path,
    len: u64,
    plain_len: u64,
    key: Option<nexo_common::backupcrypt::Key>,
    req: &UploadReq,
) -> Result<Vec<String>> {
    let mut etags = Vec::with_capacity(req.parts.len());
    for (i, url) in req.parts.iter().enumerate() {
        let start = i as u64 * req.part_size;
        let size = req.part_size.min(len.saturating_sub(start));
        let mut result = Err(anyhow!("Teil {} nicht hochgeladen", i + 1));
        for attempt in 0..3u64 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(5 * attempt)).await;
            }
            let body = match key {
                Some(k) => reqwest::Body::wrap_stream(futures_util::StreamExt::fuse(
                    sealed_stream(file.to_path_buf(), plain_len, k, start, size),
                )),
                None => reqwest::Body::wrap_stream(part_stream(file, start, size).await?),
            };
            result = match http()
                .put(url)
                .header(reqwest::header::CONTENT_LENGTH, size)
                .body(body)
                .timeout(Duration::from_secs(3600))
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => Ok(r
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string()),
                Ok(r) => Err(anyhow!(
                    "Teil {} – Speicher antwortet {}",
                    i + 1,
                    r.status()
                )),
                Err(e) => Err(anyhow!("Teil {}: {e}", i + 1)),
            };
            if result.is_ok() {
                break;
            }
        }
        etags.push(result?);
    }
    Ok(etags)
}

/// Ausschnitt einer Datei als Datenstrom (1 MB-Blöcke, ohne alles in den Speicher zu laden).
async fn part_stream(
    file: &Path,
    start: u64,
    size: u64,
) -> Result<impl futures_util::Stream<Item = std::io::Result<axum::body::Bytes>>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(file).await?;
    f.seek(std::io::SeekFrom::Start(start)).await?;
    Ok(futures_util::stream::unfold(
        f.take(size),
        |mut r| async move {
            let mut buf = vec![0u8; 1024 * 1024];
            match r.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok(axum::body::Bytes::from(buf)), r))
                }
                Err(e) => Some((Err(e), r)),
            }
        },
    ))
}

/// Ausschnitt `[start, start+size)` der verschlüsselten Fassung einer Datei als Datenstrom.
/// Jeder Block wird beim Lesen verschlüsselt; Wiederholungen liefern dieselben Bytes.
fn sealed_stream(
    file: PathBuf,
    plain_len: u64,
    key: nexo_common::backupcrypt::Key,
    start: u64,
    size: u64,
) -> impl futures_util::Stream<Item = std::io::Result<axum::body::Bytes>> {
    use nexo_common::backupcrypt::{chunks, seal_chunk, BLOCK, CHUNK, MAGIC};
    use tokio::io::AsyncSeekExt;
    let end = start + size;
    futures_util::stream::unfold((None::<tokio::fs::File>, start), move |(f, pos)| {
        let file = file.clone();
        async move {
            if pos >= end {
                return None;
            }
            let res: std::io::Result<(Vec<u8>, Option<tokio::fs::File>)> = async {
                let head = MAGIC.len() as u64;
                if pos < head {
                    return Ok((MAGIC[pos as usize..head.min(end) as usize].to_vec(), f));
                }
                let mut f = match f {
                    Some(f) => f,
                    None => tokio::fs::File::open(&file).await?,
                };
                let idx = (pos - head) / BLOCK;
                let off = ((pos - head) % BLOCK) as usize;
                let pstart = idx * CHUNK as u64;
                let plen = (plain_len.saturating_sub(pstart)).min(CHUNK as u64) as usize;
                let mut plain = vec![0u8; plen];
                f.seek(std::io::SeekFrom::Start(pstart)).await?;
                f.read_exact(&mut plain).await?;
                let sealed = seal_chunk(&key, idx, idx + 1 == chunks(plain_len), &plain);
                let take = (sealed.len() - off).min((end - pos) as usize);
                Ok((sealed[off..off + take].to_vec(), Some(f)))
            }
            .await;
            match res {
                Ok((bytes, f)) => {
                    let n = bytes.len() as u64;
                    if n == 0 {
                        return Some((
                            Err(std::io::Error::other("Ausschnitt außerhalb der Datei")),
                            (None, end),
                        ));
                    }
                    Some((Ok(axum::body::Bytes::from(bytes)), (f, pos + n)))
                }
                Err(e) => Some((Err(e), (None, end))),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sealed_parts_match_whole_file() {
        use futures_util::StreamExt;
        use nexo_common::backupcrypt::{seal_all, sealed_len, CHUNK};
        let dir = tempfile::tempdir().unwrap();
        let key = [9u8; 32];
        for len in [0usize, 10, CHUNK, 3 * CHUNK + 123] {
            let plain: Vec<u8> = (0..len).map(|i| (i % 253) as u8).collect();
            let p = dir.path().join("a");
            std::fs::write(&p, &plain).unwrap();
            let whole = seal_all(&key, &plain);
            let total = sealed_len(len as u64);
            assert_eq!(whole.len() as u64, total);
            // Kleine Teile nur bei kleinen Dateien (sonst würde jeder Block sehr oft verschlüsselt).
            let parts: &[u64] = if total < 4096 {
                &[5, total]
            } else {
                &[1_000_003, 1_500_017, total]
            };
            for &part in parts {
                let mut got = Vec::new();
                let mut start = 0;
                while start < total {
                    let size = part.min(total - start);
                    let mut s = Box::pin(sealed_stream(p.clone(), len as u64, key, start, size));
                    while let Some(b) = s.next().await {
                        got.extend_from_slice(&b.unwrap());
                    }
                    start += size;
                }
                assert!(got == whole, "Länge {len}, Teil {part}");
            }
        }
    }

    #[test]
    fn patterns() {
        assert!(
            valid_pattern("logs") && valid_pattern("*.log") && valid_pattern("plugins/dynmap/web")
        );
        assert!(
            !valid_pattern("../etc")
                && !valid_pattern("/etc")
                && !valid_pattern("--to-command=sh")
                && !valid_pattern("a\nb")
        );
        assert!(valid_top_level("world") && valid_top_level("server.properties"));
        assert!(
            !valid_top_level("world/region")
                && !valid_top_level("*")
                && !valid_top_level(".")
                && !valid_top_level("-x")
        );
    }
}

/// Gleichzeitige Hintergrund-Backups je Node (NODE_BACKUP_PARALLEL, Standard 3).
static BACKUP_SLOTS: std::sync::LazyLock<tokio::sync::Semaphore> = std::sync::LazyLock::new(|| {
    let n = std::env::var("NODE_BACKUP_PARALLEL").ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=64).contains(n)).unwrap_or(3);
    tokio::sync::Semaphore::new(n)
});
