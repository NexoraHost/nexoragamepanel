//! SFTP-Zugang zu den Server-Dateien (z. B. für FileZilla/WinSCP).
//!
//! - Anmeldung: `<panel-benutzer>.<server-kürzel>` + Panel-Passwort; geprüft wird beim Panel
//!   (Besitz des Servers, Sperre, Lizenz). Fehlversuche führen zur Sperre der IP.
//! - Jede Sitzung ist auf genau einen Server-Ordner beschränkt. Alle Zugriffe laufen über
//!   `SafeRoot` (openat2 + RESOLVE_BENEATH): Der Kernel verhindert jeden Ausbruch,
//!   auch über Symlinks oder `..`.
//! - Nur SFTP: keine Shell, keine Befehle, kein Port-Forwarding.

use crate::{
    files::{display_path, OpenMode, SafeRoot},
    panel_link::PanelClient,
    server::Manager,
};
use anyhow::{Context, Result};
use rand::RngCore;
use russh::{
    keys::{ssh_key, PrivateKey},
    server::{Auth, ChannelOpenHandle, Msg, Server as _, Session},
    Channel, ChannelId,
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    os::unix::fs::FileExt,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_FAILURES: u32 = 10;
const BAN_SECS: u64 = 900;
const MAX_HANDLES: usize = 128;
/// Gleichzeitige SFTP-Verbindungen insgesamt bzw. pro IP (Schutz vor Datei-Handle-Erschöpfung).
const MAX_CONNECTIONS: usize = 512;
const MAX_CONNECTIONS_PER_IP: u32 = 16;
const MAX_READ: u32 = 256 * 1024;

type Failures = Arc<Mutex<HashMap<IpAddr, (u32, Instant)>>>;

/// Lädt den Host-Schlüssel oder erzeugt ihn beim ersten Start (Ed25519, OpenSSH-Format).
fn host_key(path: &Path) -> Result<PrivateKey> {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(pem) = std::fs::read_to_string(path) {
        return PrivateKey::from_openssh(pem).context("SFTP-Host-Schlüssel lesen");
    }
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    let key = PrivateKey::from(ssh_key::private::Ed25519Keypair::from_seed(&seed));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    {
        // Von Anfang an nur für root lesbar (kein kurzes Zeitfenster mit Standardrechten).
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(key.to_openssh(ssh_key::LineEnding::LF)?.as_bytes())?;
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(key)
}

pub async fn serve(
    bind: String,
    key_path: &Path,
    mgr: Arc<Manager>,
    panel: Arc<PanelClient>,
) -> Result<()> {
    let key = host_key(key_path)?;
    tracing::info!(
        "SFTP lauscht auf {bind} (Host-Schlüssel {})",
        key.public_key().fingerprint(ssh_key::HashAlg::Sha256)
    );
    let config = russh::server::Config {
        auth_rejection_time: Duration::from_secs(2),
        auth_rejection_time_initial: Some(Duration::from_secs(0)),
        // Wie OpenSSH (MaxAuthTries 6); die „none“-Probe der Clients zählt mit. Brute-Force bremst die IP-Sperre.
        max_auth_attempts: 6,
        methods: russh::MethodSet::from(&[russh::MethodKind::Password][..]),
        inactivity_timeout: Some(Duration::from_secs(1800)),
        keys: vec![key],
        ..Default::default()
    };
    let mut server = SftpServer {
        mgr,
        panel,
        failures: Default::default(),
        conns: Default::default(),
    };
    let addr: SocketAddr = bind.parse().context("NODE_SFTP_BIND")?;
    server.run_on_address(Arc::new(config), addr).await?;
    Ok(())
}

#[derive(Clone)]
struct SftpServer {
    mgr: Arc<Manager>,
    panel: Arc<PanelClient>,
    failures: Failures,
    conns: Arc<std::sync::Mutex<(usize, HashMap<IpAddr, u32>)>>,
}

/// Zählt offene Verbindungen; beim Schließen (Drop) automatisch wieder frei.
struct ConnGuard {
    conns: Arc<std::sync::Mutex<(usize, HashMap<IpAddr, u32>)>>,
    ip: Option<IpAddr>,
    over_limit: bool,
}

impl ConnGuard {
    fn new(
        conns: Arc<std::sync::Mutex<(usize, HashMap<IpAddr, u32>)>>,
        ip: Option<IpAddr>,
    ) -> Self {
        let over_limit = {
            let mut c = conns.lock().unwrap();
            c.0 += 1;
            let per_ip = ip.map(|ip| {
                let n = c.1.entry(ip).or_insert(0);
                *n += 1;
                *n
            });
            c.0 > MAX_CONNECTIONS || per_ip.is_some_and(|n| n > MAX_CONNECTIONS_PER_IP)
        };
        Self {
            conns,
            ip,
            over_limit,
        }
    }
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        let mut c = self.conns.lock().unwrap();
        c.0 = c.0.saturating_sub(1);
        if let Some(ip) = self.ip {
            if let Some(n) = c.1.get_mut(&ip) {
                *n -= 1;
                if *n == 0 {
                    c.1.remove(&ip);
                }
            }
        }
    }
}

impl russh::server::Server for SftpServer {
    type Handler = SshSession;

    fn new_client(&mut self, peer: Option<SocketAddr>) -> SshSession {
        SshSession {
            guard: ConnGuard::new(self.conns.clone(), peer.map(|p| p.ip())),
            mgr: self.mgr.clone(),
            panel: self.panel.clone(),
            failures: self.failures.clone(),
            peer: peer.map(|p| p.ip()),
            granted: None,
            channels: HashMap::new(),
        }
    }
}

struct SshSession {
    guard: ConnGuard,
    mgr: Arc<Manager>,
    panel: Arc<PanelClient>,
    failures: Failures,
    peer: Option<IpAddr>,
    /// Nach erfolgreicher Anmeldung: Benutzer + eingesperrtes Server-Verzeichnis.
    granted: Option<(String, SafeRoot, uuid::Uuid)>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl SshSession {
    fn banned(&self) -> bool {
        let Some(ip) = self.peer else { return false };
        let mut f = self.failures.lock().unwrap();
        f.retain(|_, (_, t)| t.elapsed().as_secs() < BAN_SECS);
        f.get(&ip).is_some_and(|(n, _)| *n >= MAX_FAILURES)
    }

    fn record_failure(&self) {
        if let Some(ip) = self.peer {
            let mut f = self.failures.lock().unwrap();
            let e = f.entry(ip).or_insert((0, Instant::now()));
            e.0 += 1;
            if e.0 == MAX_FAILURES {
                tracing::warn!(%ip, "SFTP: IP nach {MAX_FAILURES} Fehlversuchen für {} min gesperrt", BAN_SECS / 60);
            }
        }
    }
}

/// Ablehnung, bei der weiterhin nur „password“ angeboten wird – Clients dürfen sich vertippen
/// und es in derselben Verbindung erneut versuchen (wie bei OpenSSH).
fn reject_password() -> Auth {
    Auth::Reject {
        proceed_with_methods: Some(russh::MethodSet::from(&[russh::MethodKind::Password][..])),
        partial_success: false,
    }
}

impl russh::server::Handler for SshSession {
    type Error = anyhow::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if self.guard.over_limit || self.banned() || user.len() > 128 || password.len() > 1024 {
            return Ok(reject_password());
        }
        let ip = self.peer.map(|i| i.to_string()).unwrap_or_default();
        match self.panel.sftp_auth(user, password, &ip).await {
            Ok(Some(grant)) => {
                if let Some(root) = self.mgr.files(grant.server_id).await {
                    tracing::info!(user = %grant.username, server = %grant.server_id, %ip, "SFTP-Anmeldung");
                    self.granted = Some((grant.username, root, grant.server_id));
                    return Ok(Auth::Accept);
                }
                self.record_failure();
                Ok(reject_password())
            }
            Ok(None) => {
                self.record_failure();
                Ok(reject_password())
            }
            Err(e) => {
                tracing::warn!("SFTP-Anmeldung nicht prüfbar: {e:#}");
                Ok(reject_password())
            }
        }
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(reject_password())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.granted.is_none() || self.channels.len() >= 8 {
            return Ok(()); // Handle fallen lassen = ablehnen
        }
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let (Some((_, _, server_id)), "sftp", Some(channel)) =
            (&self.granted, name, self.channels.remove(&channel_id))
        else {
            session.channel_failure(channel_id)?;
            return Ok(());
        };
        session.channel_success(channel_id)?;
        russh_sftp::server::run(
            channel.into_stream(),
            SftpHandler {
                mgr: self.mgr.clone(),
                server_id: *server_id,
                handles: HashMap::new(),
                next: 0,
            },
        )
        .await;
        Ok(())
    }

    // Keine Shell, keine Befehle, kein Terminal – ausschließlich SFTP.
    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        _data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.close(channel)?;
        Ok(())
    }
}

enum OpenHandle {
    File {
        file: Arc<std::fs::File>,
        path: String,
    },
    Dir(Vec<File>),
}

struct SftpHandler {
    mgr: Arc<Manager>,
    server_id: uuid::Uuid,
    handles: HashMap<String, OpenHandle>,
    next: u64,
}

/// Wandelt interne Fehler in SFTP-Statuscodes um (ohne Details nach außen zu geben).
fn status_of(e: &anyhow::Error) -> StatusCode {
    if let Some(io) = e.chain().find_map(|c| c.downcast_ref::<std::io::Error>()) {
        return match io.kind() {
            std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
            std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
            _ => match io.raw_os_error() {
                // EXDEV: Pfad würde das Server-Verzeichnis verlassen (RESOLVE_BENEATH); ELOOP: Symlink
                Some(libc::EXDEV) | Some(libc::ELOOP) => StatusCode::PermissionDenied,
                _ => StatusCode::Failure,
            },
        };
    }
    if e.to_string().contains("verlässt") {
        StatusCode::PermissionDenied
    } else {
        StatusCode::Failure
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, StatusCode> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(status_of(&e)),
        Err(_) => Err(StatusCode::Failure),
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn attrs_of(meta: &std::fs::Metadata) -> FileAttributes {
    let mut a = FileAttributes::from(meta);
    // Interne UIDs nicht preisgeben – aus Kundensicht gehört alles ihm.
    a.uid = Some(1000);
    a.gid = Some(1000);
    a.user = Some("container".into());
    a.group = Some("container".into());
    a
}

impl SftpHandler {
    /// Bei jedem Zugriff prüfen, nicht nur beim Anmelden: Während einer Installation (läuft als root)
    /// darf niemand Dateien austauschen, die der Installer gleich ausführt.
    async fn live_root(&self) -> Result<crate::files::SafeRoot, StatusCode> {
        self.mgr.files(self.server_id).await.ok_or(StatusCode::PermissionDenied)
    }

    fn new_handle(&mut self, h: OpenHandle) -> Result<String, StatusCode> {
        if self.handles.len() >= MAX_HANDLES {
            return Err(StatusCode::Failure);
        }
        self.next += 1;
        let id = format!("h{}", self.next);
        self.handles.insert(id.clone(), h);
        Ok(id)
    }
}

impl russh_sftp::server::Handler for SftpHandler {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _ext: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        Ok(Name {
            id,
            files: vec![File::dummy(display_path(&path))],
        })
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let root = self.live_root().await?;
        let entries = blocking(move || root.list_meta(&path)).await?;
        let files = entries
            .iter()
            .map(|(n, m)| File::new(n.clone(), attrs_of(m)))
            .collect();
        let handle = self.new_handle(OpenHandle::Dir(files))?;
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, Self::Error> {
        match self.handles.get_mut(&handle) {
            Some(OpenHandle::Dir(rest)) if !rest.is_empty() => {
                let n = rest.len().min(128);
                Ok(Name {
                    id,
                    files: rest.drain(..n).collect(),
                })
            }
            Some(OpenHandle::Dir(_)) => Err(StatusCode::Eof),
            _ => Err(StatusCode::Failure),
        }
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let mode = OpenMode {
            read: pflags.contains(OpenFlags::READ),
            write: pflags.contains(OpenFlags::WRITE) || pflags.contains(OpenFlags::APPEND),
            create: pflags.contains(OpenFlags::CREATE),
            truncate: pflags.contains(OpenFlags::TRUNCATE),
            append: pflags.contains(OpenFlags::APPEND),
            exclusive: pflags.contains(OpenFlags::EXCLUDE),
        };
        let root = self.live_root().await?;
        let path = filename.clone();
        let file = blocking(move || root.open_file(&path, mode)).await?;
        let handle = self.new_handle(OpenHandle::File {
            file: Arc::new(file),
            path: filename,
        })?;
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, Self::Error> {
        self.handles.remove(&handle).ok_or(StatusCode::Failure)?;
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let Some(OpenHandle::File { file, .. }) = self.handles.get(&handle) else {
            return Err(StatusCode::Failure);
        };
        let file = file.clone();
        let data = blocking(move || {
            let mut buf = vec![0u8; len.min(MAX_READ) as usize];
            let n = file.read_at(&mut buf, offset)?;
            buf.truncate(n);
            Ok(buf)
        })
        .await?;
        if data.is_empty() {
            return Err(StatusCode::Eof);
        }
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let Some(OpenHandle::File { file, .. }) = self.handles.get(&handle) else {
            return Err(StatusCode::Failure);
        };
        let file = file.clone();
        // Offene Datei während einer Installation nicht weiterbeschreiben (siehe `live_root`).
        self.live_root().await?;
        // Plattenlimit: der Daemon schreibt als root (umgeht Kernel-Quotas) → hier prüfen.
        if self
            .mgr
            .check_space(self.server_id, data.len() as u64)
            .await
            .is_err()
        {
            return Err(StatusCode::Failure);
        }
        blocking(move || Ok(file.write_all_at(&data, offset)?)).await?;
        Ok(ok(id))
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let root = self.live_root().await?;
        let meta = blocking(move || root.stat(&path, true)).await?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let root = self.live_root().await?;
        let meta = blocking(move || root.stat(&path, false)).await?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn fstat(&mut self, id: u32, handle: String) -> Result<Attrs, Self::Error> {
        let Some(OpenHandle::File { file, .. }) = self.handles.get(&handle) else {
            return Err(StatusCode::Failure);
        };
        let meta = file.metadata().map_err(|_| StatusCode::Failure)?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&meta),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let root = self.live_root().await?;
        blocking(move || {
            root.set_attrs(
                &path,
                attrs.permissions,
                attrs.size,
                attrs.mtime,
                attrs.atime,
            )
        })
        .await?;
        Ok(ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let Some(OpenHandle::File { path, .. }) = self.handles.get(&handle) else {
            return Err(StatusCode::Failure);
        };
        let (root, path) = (self.live_root().await?, path.clone());
        blocking(move || {
            root.set_attrs(
                &path,
                attrs.permissions,
                attrs.size,
                attrs.mtime,
                attrs.atime,
            )
        })
        .await?;
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        let root = self.live_root().await?;
        blocking(move || root.remove_file(&filename)).await?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let root = self.live_root().await?;
        blocking(move || root.mkdir(&path)).await?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        let root = self.live_root().await?;
        blocking(move || root.rmdir(&path)).await?;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        let root = self.live_root().await?;
        blocking(move || root.rename(&oldpath, &newpath)).await?;
        Ok(ok(id))
    }
}
