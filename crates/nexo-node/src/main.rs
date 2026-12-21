//! NexoraGamePanel Node-Daemon: verwaltet Gameserver auf einer Maschine.
//!
//! Kein Docker: Images werden direkt aus der Registry geladen, Container mit `crun`
//! gestartet und per cgroups v2 begrenzt. Der Daemon ist selbst der Supervisor.

mod api;
mod apparmor;
mod archive;
mod backup;
mod cache;
mod config;
mod configfiles;
mod database;
mod fetch;
mod files;
mod image;
mod net;
mod panel_link;
mod quota;
mod ready;
mod workshop;
mod runtime;
mod server;
mod sftp;
mod shim;
mod sleep;
mod tls;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::bail;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    // `nexo-node shim <id> <bundle> <crun> <dir>` – vom Daemon über systemd-run gestartet.
    // Pro laufendem Gameserver gibt es einen Shim: er bekommt bewusst nur EINEN Thread
    // (statt eines Worker-Threads pro CPU-Kern) – bei hunderten Servern spart das viel RAM.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("shim") {
        nexo_common::init_tracing();
        let [_, _, id, bundle, crun, dir] = args.as_slice() else {
            bail!("Aufruf: nexo-node shim <id> <bundle> <crun> <dir>");
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        return rt.block_on(shim::run(
            id.clone(),
            bundle.into(),
            crun.into(),
            dir.into(),
        ));
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(daemon(args))
}

async fn daemon(args: Vec<String>) -> anyhow::Result<()> {
    nexo_common::load_env();
    nexo_common::init_tracing();
    let _ = rustls::crypto::ring::default_provider().install_default();

    // `nexo-node fingerprint` – zeigt den Zertifikats-Fingerprint für das Panel an.
    if args.get(1).map(String::as_str) == Some("fingerprint") {
        let cfg = config::NodeConfig::from_env()?;
        let files = tls::ensure(&cfg.tls_dir)?;
        println!("{}", tls::fingerprint(&files.cert)?);
        return Ok(());
    }

    if unsafe { libc::geteuid() } != 0 {
        bail!("Der Node-Daemon muss als root laufen (Container-Verwaltung)");
    }
    let cfg = config::NodeConfig::from_env()?;
    let host = runtime::HostInfo::detect(&cfg.crun);
    if !host.cgroup_v2 {
        bail!("cgroups v2 wird benötigt");
    }
    if host.oci_runtime.is_none() {
        bail!("crun nicht gefunden: {}", cfg.crun.display());
    }
    tracing::info!(?host, "Host erkannt");

    let bind = cfg.bind.clone();
    let tls = if cfg.tls {
        Some(tls::ensure(&cfg.tls_dir)?)
    } else {
        None
    };
    let panel = Arc::new(panel_link::PanelClient::load(
        cfg.data_root.join("panel.json"),
        cfg.token.clone(),
    )?);
    let (sftp_bind, sftp_key) = (cfg.sftp_bind.clone(), cfg.tls_dir.join("sftp_host_ed25519"));
    cache::load(&cfg.data_root);
    let mgr = server::Manager::new(cfg).await?;
    let _ = mgr.panel.set(panel.clone());
    api::spawn_cpu_sampler();
    cache::spawn();
    if sftp_bind != "off" {
        let (mgr, panel) = (mgr.clone(), panel.clone());
        tokio::spawn(async move {
            if let Err(e) = sftp::serve(sftp_bind, &sftp_key, mgr, panel).await {
                tracing::error!("SFTP-Server beendet: {e:#}");
            }
        });
    }
    let allow = api::parse_allow(&nexo_common::env_or("NODE_API_ALLOW", ""))?;
    if !allow.is_empty() {
        tracing::info!(
            "Node-API nur für: {}",
            nexo_common::env_or("NODE_API_ALLOW", "")
        );
    }
    let app = api::router(api::AppState {
        mgr,
        host,
        failures: Default::default(),
        allow: Arc::new(allow),
        panel,
    });

    match tls {
        Some(files) => {
            tracing::info!(
                "{} Node v{} lauscht auf https://{bind} (Fingerprint {})",
                nexo_common::PRODUCT_NAME,
                nexo_common::VERSION,
                tls::fingerprint(&files.cert)?
            );
            let config =
                axum_server::tls_rustls::RustlsConfig::from_pem_file(&files.cert, &files.key)
                    .await?;
            axum_server::bind_rustls(bind.parse()?, config)
                .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await?;
        }
        None => {
            tracing::warn!("NODE_TLS=off – Node-API unverschlüsselt (nur für Entwicklung)");
            tracing::info!(
                "{} Node v{} lauscht auf http://{bind}",
                nexo_common::PRODUCT_NAME,
                nexo_common::VERSION
            );
            let listener = tokio::net::TcpListener::bind(&bind).await?;
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await?;
        }
    }
    Ok(())
}
