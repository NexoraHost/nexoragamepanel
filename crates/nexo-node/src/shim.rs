//! Shim: hält einen laufenden Gameserver unabhängig vom Daemon am Leben.
//!
//! Pro Server startet der Daemon `nexo-node shim …` als eigene transiente systemd-Unit
//! (`nexo-shim-<id>.service`). Der Shim startet `crun run`, hält stdin/stdout, puffert die
//! letzten Konsolenzeilen und stellt sie über einen Unix-Socket bereit. Startet der Daemon
//! neu (Update, Absturz), laufen Gameserver weiter; der Daemon verbindet sich danach neu.
//!
//! Protokoll: zeilenweise JSON. Shim → Client: `hello`, `line`, `exit`. Client → Shim: `stdin`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::{
        unix::{OwnedReadHalf, OwnedWriteHalf},
        UnixListener, UnixStream,
    },
    process::Command,
    sync::{broadcast, Mutex},
};

pub const PROTOCOL_VERSION: u32 = 1;
/// Längere Zeilen werden umbrochen (Schutz vor Spam mit Riesenzeilen).
pub const MAX_LINE_BYTES: u64 = 8 * 1024;
/// Puffer für Live-Abonnenten (hier nur der Daemon, der schnell liest).
const BROADCAST_SLOTS: usize = 512;

/// Konsolen-Verlauf, begrenzt nach Zeilen UND Bytes – ein Server, der Riesenzeilen spammt,
/// kann so den Speicher des Nodes nicht aufblähen (höchstens ~256 KiB pro Server).
#[derive(Default)]
pub struct History {
    lines: VecDeque<String>,
    bytes: usize,
}

impl History {
    pub const MAX_LINES: usize = 1000;
    pub const MAX_BYTES: usize = 256 * 1024;

    pub fn push(&mut self, line: String) {
        self.bytes += line.len();
        self.lines.push_back(line);
        while self.lines.len() > Self::MAX_LINES || self.bytes > Self::MAX_BYTES {
            match self.lines.pop_front() {
                Some(old) => self.bytes -= old.len(),
                None => break,
            }
        }
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ShimMsg {
    Hello {
        version: u32,
        started_at: i64,
        history: Vec<String>,
    },
    Line {
        d: String,
    },
    Exit {
        code: Option<i32>,
        signal: Option<i32>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    Stdin { d: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

pub fn socket_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

pub fn exit_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.exit"))
}

pub fn unit_name(id: &str) -> String {
    format!("nexo-shim-{id}")
}

// ---------------- Shim-Prozess ----------------

struct Shared {
    history: StdMutex<History>,
    tx: broadcast::Sender<String>,
    stdin: Mutex<Option<Box<dyn tokio::io::AsyncWrite + Unpin + Send>>>,
    started_at: i64,
}

impl Shared {
    fn push(&self, line: String) {
        let msg = serde_json::to_string(&ShimMsg::Line { d: line.clone() }).unwrap_or_default();
        // Unter dem History-Lock senden: neue Clients bekommen so weder Lücken noch Doppelte.
        let mut h = self.history.lock().unwrap();
        h.push(line);
        let _ = self.tx.send(msg);
    }
}

pub async fn run(id: String, bundle: PathBuf, crun: PathBuf, dir: PathBuf) -> Result<()> {
    // Eigener Prozessname, damit z. B. `pkill nexo-node` nie laufende Gameserver trifft.
    unsafe {
        libc::prctl(
            libc::PR_SET_NAME,
            c"nexo-shim".as_ptr() as libc::c_ulong,
            0,
            0,
            0,
        )
    };
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let sock = socket_path(&dir, &id);
    let exit_file = exit_path(&dir, &id);
    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_file(&exit_file);

    let mut cmd = Command::new(&crun);
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("XDG_RUNTIME_DIR")
        .arg("--systemd-cgroup")
        .arg("run")
        .arg("--bundle")
        .arg(&bundle)
        .arg(&id);
    // Wie bei Pterodactyl/Docker bekommt der Gameserver ein Terminal: Viele Server puffern ihre
    // Ausgabe sonst (Startmeldung kommt nie an) oder beenden sich, weil sie eine Konsole erwarten.
    let pty = open_pty()
        .map_err(|e| eprintln!("Terminal nicht verfügbar, nutze Pipes: {e:#}"))
        .ok();
    let (mut child, stdin, readers): (
        _,
        Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
        Vec<Box<dyn AsyncRead + Unpin + Send>>,
    ) = match pty {
        Some((master, slave)) => {
            cmd.stdin(Stdio::from(slave.try_clone()?))
                .stdout(Stdio::from(slave.try_clone()?))
                .stderr(Stdio::from(slave));
            let child = cmd.spawn().context("crun starten")?;
            // `slave` ist in `cmd` verbraucht; nach spawn hält nur noch der Container die Terminal-Seite offen.
            drop(cmd);
            let reader = tokio::fs::File::from_std(std::fs::File::from(master.try_clone()?));
            let writer = tokio::fs::File::from_std(std::fs::File::from(master));
            (child, Box::new(writer), vec![Box::new(reader)])
        }
        None => {
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("crun starten")?;
            let stdin = child.stdin.take().context("stdin")?;
            let readers: Vec<Box<dyn AsyncRead + Unpin + Send>> = vec![
                Box::new(child.stdout.take().context("stdout")?),
                Box::new(child.stderr.take().context("stderr")?),
            ];
            (child, Box::new(stdin), readers)
        }
    };

    let shared = Arc::new(Shared {
        history: StdMutex::new(History::default()),
        tx: broadcast::channel(BROADCAST_SLOTS).0,
        stdin: Mutex::new(Some(stdin)),
        started_at: chrono::Utc::now().timestamp(),
    });
    let readers: Vec<_> = readers
        .into_iter()
        .map(|r| tokio::spawn(read_output(shared.clone(), r)))
        .collect();

    let listener = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
    let accept_shared = shared.clone();
    let accept = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve_client(accept_shared.clone(), stream));
        }
    });

    let status = child.wait().await?;
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        for r in readers {
            let _ = r.await;
        }
    })
    .await;
    let info = ExitInfo {
        code: status.code(),
        signal: status.signal(),
    };
    std::fs::write(&exit_file, serde_json::to_vec(&info)?)?;
    let _ = shared.tx.send(serde_json::to_string(&ShimMsg::Exit {
        code: info.code,
        signal: info.signal,
    })?);
    // Kurz warten, damit verbundene Clients die Exit-Meldung sicher erhalten.
    tokio::time::sleep(Duration::from_millis(500)).await;
    accept.abort();
    let _ = std::fs::remove_file(&sock);
    Ok(())
}

/// Terminal-Paar für den Gameserver: ohne Echo (Befehle erscheinen nicht doppelt), ohne
/// Zeilenende-Umwandlung, 200×50 Zeichen. Die Panel-Seite (`master`) bleibt nur im Shim.
fn open_pty() -> Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let (mut m, mut s) = (-1, -1);
    let ws = libc::winsize {
        ws_row: 50,
        ws_col: 200,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), &ws) } != 0 {
        bail!("openpty: {}", std::io::Error::last_os_error());
    }
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
    for fd in [m, s] {
        // Nicht an fremde Prozesse vererben (der Container bekommt nur seine Kopien als stdin/out/err).
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(s, &mut t) } == 0 {
        t.c_lflag &= !(libc::ECHO | libc::ECHONL);
        t.c_oflag &= !libc::OPOST;
        unsafe { libc::tcsetattr(s, libc::TCSANOW, &t) };
    }
    Ok((master, slave))
}

async fn read_output(shared: Arc<Shared>, reader: impl AsyncRead + Unpin) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        match (&mut reader)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut buf)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) => shared.push(
                String::from_utf8_lossy(&buf)
                    .trim_end_matches(['\n', '\r'])
                    .to_string(),
            ),
        }
    }
}

async fn serve_client(shared: Arc<Shared>, stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let (hello, mut rx) = {
        let h = shared.history.lock().unwrap();
        let hello = ShimMsg::Hello {
            version: PROTOCOL_VERSION,
            started_at: shared.started_at,
            history: h.to_vec(),
        };
        (hello, shared.tx.subscribe())
    };
    let Ok(mut first) = serde_json::to_string(&hello) else {
        return;
    };
    first.push('\n');
    if write.write_all(first.as_bytes()).await.is_err() {
        return;
    }
    let mut lines = BufReader::new(read).lines();
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(mut m) => {
                    m.push('\n');
                    if write.write_all(m.as_bytes()).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            line = lines.next_line() => match line {
                Ok(Some(l)) => {
                    if let Ok(ClientMsg::Stdin { d }) = serde_json::from_str(&l) {
                        if let Some(stdin) = shared.stdin.lock().await.as_mut() {
                            let _ = stdin.write_all(d.as_bytes()).await;
                            let _ = stdin.flush().await;
                        }
                    }
                }
                _ => break,
            },
        }
    }
}

// ---------------- Daemon-Seite ----------------

pub struct ShimConn {
    pub started_at: i64,
    pub history: Vec<String>,
    pub reader: Lines<BufReader<OwnedReadHalf>>,
    pub writer: OwnedWriteHalf,
}

/// Verbindet sich mit einem laufenden Shim.
pub async fn connect(dir: &Path, id: &str) -> Result<ShimConn> {
    let stream = UnixStream::connect(socket_path(dir, id)).await?;
    let (read, writer) = stream.into_split();
    let mut reader = BufReader::new(read).lines();
    let first = tokio::time::timeout(Duration::from_secs(5), reader.next_line())
        .await
        .context("Shim antwortet nicht")??
        .context("Shim hat Verbindung geschlossen")?;
    match serde_json::from_str::<ShimMsg>(&first)? {
        ShimMsg::Hello {
            version,
            started_at,
            history,
        } => {
            if version != PROTOCOL_VERSION {
                tracing::warn!(
                    container = id,
                    "Shim-Protokoll v{version}, erwartet v{PROTOCOL_VERSION}"
                );
            }
            Ok(ShimConn {
                started_at,
                history,
                reader,
                writer,
            })
        }
        _ => bail!("unerwartete erste Nachricht vom Shim"),
    }
}

/// Startet den Shim als eigene systemd-Unit (außerhalb der cgroup des Daemons) und verbindet sich.
pub async fn spawn(dir: &Path, id: &str, bundle: &Path, crun: &Path) -> Result<ShimConn> {
    let unit = unit_name(id);
    let _ = Command::new("systemctl")
        .args(["stop", &unit])
        .output()
        .await;
    let _ = Command::new("systemctl")
        .args(["reset-failed", &unit])
        .output()
        .await;
    let sock = socket_path(dir, id);
    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_file(exit_path(dir, id));
    // Nach einem Update ist die laufende Datei ersetzt: Linux meldet dann „… (deleted)“. Die neue
    // Datei liegt unter demselben Pfad – die nehmen (der Node startet ohnehin gleich neu).
    let mut exe = std::env::current_exe()?;
    if let Some(p) = exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        exe = std::path::PathBuf::from(p);
    }
    let out = Command::new("systemd-run")
        .args([
            "--unit",
            &unit,
            "--collect",
            "--quiet",
            "--property=Type=exec",
        ])
        // Beim Stoppen der Unit nur den Shim sofort beenden – der Container liegt in einer
        // eigenen cgroup und wird vorher gezielt über crun aufgeräumt.
        .args([
            "--property=KillSignal=SIGKILL",
            "--property=TimeoutStopSec=5",
        ])
        // Obergrenze für den Shim selbst (er braucht wenige MB; der Gameserver hat sein eigenes Limit).
        .args(["--property=MemoryMax=256M", "--property=TasksMax=64"])
        .arg("--description=NexoraGamePanel Gameserver-Shim")
        .arg(exe)
        .arg("shim")
        .arg(id)
        .arg(bundle)
        .arg(crun)
        .arg(dir)
        .output()
        .await
        .context("systemd-run")?;
    if !out.status.success() {
        bail!(
            "Shim starten: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut last_err = anyhow::anyhow!("Shim-Socket erscheint nicht");
    for _ in 0..150 {
        if sock.exists() {
            match connect(dir, id).await {
                Ok(conn) => return Ok(conn),
                Err(e) => last_err = e,
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(last_err.context("Verbindung zum Shim"))
}

pub async fn stop_unit(id: &str) {
    let _ = Command::new("systemctl")
        .args(["stop", &unit_name(id)])
        .output()
        .await;
}

pub fn read_exit(dir: &Path, id: &str) -> Option<ExitInfo> {
    serde_json::from_slice(&std::fs::read(exit_path(dir, id)).ok()?).ok()
}

pub fn describe_exit(info: &Option<ExitInfo>) -> String {
    match info {
        Some(ExitInfo { code: Some(c), .. }) => format!("Exit-Code {c}"),
        Some(ExitInfo {
            signal: Some(s), ..
        }) => format!("Signal {s}"),
        _ => "unbekannter Status".into(),
    }
}
