//! NexoraGamePanel Panel: API + Weboberfläche.

mod account;
mod apikey;
mod auth;
mod branding;
mod crypto;
mod demo;
mod embed;
mod error;
mod jobs;
mod site;
mod mail;
mod node_client;
mod notify;
mod pinning;
mod prefetch;
mod routes;
mod s3;
mod setup;
mod sso;
mod state;
mod webhooks;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderValue},
    middleware,
    routing::{get, post},
    Json, Router,
};
use nexo_common::{env_or, env_required};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::{net::SocketAddr, time::Duration};
use tower_http::{
    compression::CompressionLayer,
    services::ServeDir,
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    nexo_common::load_env();
    nexo_common::init_tracing();
    let _ = rustls::crypto::ring::default_provider().install_default();

    // `nexo-panel apply-domain [--dry-run]` – root-Helfer (systemd), braucht keine Datenbank.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("apply-domain") {
        let dir = std::path::PathBuf::from(env_or("PANEL_STATE_DIR", "/var/lib/nexoforge-panel"));
        let cfg = setup::apply_domain(&dir, args.iter().any(|a| a == "--dry-run"))?;
        println!("{cfg}");
        return Ok(());
    }

    // `nexo-panel restore-db <datei>` – Datenbank-Backup einspielen (Panel vorher stoppen).
    if args.get(1).map(String::as_str) == Some("restore-db") {
        let file = args.get(2).ok_or_else(|| anyhow::anyhow!("Aufruf: nexo-panel restore-db <datei>"))?;
        routes::dbbackup::restore_cli(file).await?;
        println!("Wiederhergestellt. Jetzt das Panel starten (gleicher PANEL_APP_KEY wie beim Backup nötig).");
        return Ok(());
    }

    let db = PgPoolOptions::new()
        .max_connections(32)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&env_required("PANEL_DATABASE_URL")?)
        .await?;
    sqlx::migrate!("../../migrations/panel").run(&db).await?;
    let web_dir = env_or("PANEL_WEB_DIR", "/opt/nexoforge/web/dist");
    let state = state::AppState::new(db, &web_dir).await?;

    // CLI: nexo-panel setup-code – neuen Einrichtungscode für den Web-Assistenten erzeugen.
    if args.get(1).map(String::as_str) == Some("setup-code") {
        match setup::new_code(&state).await {
            Ok(code) => println!("{code}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }

    // CLI: nexo-panel setup-auto <domain> <email> – Einrichtung ohne Browser.
    if args.get(1).map(String::as_str) == Some("setup-auto") {
        let (Some(domain), Some(email)) = (args.get(2), args.get(3)) else {
            anyhow::bail!("Aufruf: nexo-panel setup-auto <domain> <email>");
        };
        let password = setup::auto(&state, domain, email).await?;
        println!("Admin 'admin' angelegt. Passwort: {password}");
        return Ok(());
    }

    // CLI: nexo-panel join-token – Beitrittslink-Token für eine Node auf DIESEM Server (Installer, --node).
    if args.get(1).map(String::as_str) == Some("join-token") {
        let admin: Option<(uuid::Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE tenant_id = $1 AND is_admin AND NOT disabled ORDER BY created_at LIMIT 1")
            .bind(state.tenant_id)
            .fetch_optional(&state.db)
            .await?;
        let Some((admin,)) = admin else { anyhow::bail!("Noch kein Administrator – erst die Einrichtung abschließen") };
        let token = crypto::random_token(24);
        sqlx::query("INSERT INTO node_join_tokens (token_hash, tenant_id, created_by, expires_at) VALUES ($1, $2, $3, now() + interval '15 minutes')")
            .bind(crypto::sha256_hex(&token))
            .bind(state.tenant_id)
            .bind(admin)
            .execute(&state.db)
            .await?;
        println!("{token}");
        return Ok(());
    }

    // CLI: nexo-panel require-2fa on|off – 2FA-Pflicht für Admins umschalten (z. B. wenn man
    // ohne eingerichtete 2FA nicht mehr in die Verwaltung kommt).
    if args.get(1).map(String::as_str) == Some("require-2fa") {
        let on = match args.get(2).map(String::as_str) {
            Some("on") => true,
            Some("off") => false,
            _ => anyhow::bail!("Aufruf: nexo-panel require-2fa on|off"),
        };
        sqlx::query("INSERT INTO panel_settings (tenant_id, require_2fa_admin) VALUES ($1, $2) ON CONFLICT (tenant_id) DO UPDATE SET require_2fa_admin = $2")
            .bind(state.tenant_id)
            .bind(on)
            .execute(&state.db)
            .await?;
        state.audit(None, None, "security.require_2fa", serde_json::json!({ "enabled": on, "via": "cli" })).await;
        println!("{}", if on { "2FA ist jetzt für Administratoren Pflicht." } else { "2FA ist für Administratoren nicht mehr Pflicht." });
        return Ok(());
    }

    // CLI: nexo-panel create-admin <benutzer> <email>
    if args.get(1).map(String::as_str) == Some("create-admin") {
        let (Some(user), Some(email)) = (args.get(2), args.get(3)) else {
            anyhow::bail!("Aufruf: nexo-panel create-admin <benutzer> <email>");
        };
        let password = auth::create_admin(&state, user, email).await?;
        println!("Admin '{user}' angelegt. Passwort: {password}");
        return Ok(());
    }

    // Allen Nodes die aktuelle Panel-Adresse mitteilen (z. B. nach Domainwechsel).
    let link_state = state.clone();
    tokio::spawn(async move {
        let ids: Vec<(uuid::Uuid,)> = sqlx::query_as("SELECT id FROM nodes WHERE tenant_id = $1").bind(link_state.tenant_id).fetch_all(&link_state.db).await.unwrap_or_default();
        for (id,) in ids {
            if let Err(e) = link_state.link_node(id).await {
                tracing::warn!(node = %id, "Node nicht erreichbar beim Verknüpfen: {e}");
            }
        }
    });

    // Webhooks im Hintergrund zustellen und Statuswechsel der Server beobachten.
    tokio::spawn(webhooks::worker(state.clone()));
    tokio::spawn(webhooks::state_watcher(state.clone()));
    // Auslastung der Nodes messen (Überbuchungs-Empfehlungen, ggf. automatisch anpassen).
    tokio::spawn(routes::capacity::worker(state.clone()));

    tokio::spawn(routes::schedules::worker(state.clone()));
    tokio::spawn(routes::backups::worker(state.clone()));
    tokio::spawn(routes::backups::leftover_worker(state.clone()));
    tokio::spawn(demo::keeper(state.clone()));
    if demo::enabled(&state) {
        tracing::warn!("Demo-Modus aktiv: alles schreibgeschützt, Anmeldung ohne Passwort als Demo-Konto");
    }
    tokio::spawn(jobs::recover(state.clone()));
    tokio::spawn(notify::watcher(state.clone()));
    tokio::spawn(routes::dbbackup::worker(state.clone()));
    tokio::spawn(routes::usage::sampler(state.clone()));
    tokio::spawn(prefetch::worker(state.clone()));
    tokio::spawn(routes::privacy::worker(state.clone()));
    tokio::spawn(routes::trash::worker(state.clone()));
    tokio::spawn(routes::ports::worker(state.clone()));
    tokio::spawn(routes::sleep::cleanup(state.clone()));
    // Abgelaufenes regelmäßig entfernen (Sitzungen, Einmal-Links, Beitritts-Tokens, alte Webhook-Protokolle).
    let cleanup_db = state.db.clone();
    tokio::spawn(async move {
        loop {
            for q in [
                "DELETE FROM sessions WHERE expires_at < now()",
                "DELETE FROM sso_tokens WHERE expires_at < now() - interval '1 day'",
                "DELETE FROM node_join_tokens WHERE expires_at < now() - interval '1 day'",
                "DELETE FROM server_invites WHERE expires_at < now()",
                "DELETE FROM login_challenges WHERE expires_at < now()",
                "DELETE FROM password_resets WHERE expires_at < now()",
                "DELETE FROM log_shares WHERE expires_at < now()",
                // Zugestellt ist immer nach dem Anlegen: created_at < 30 Tage grenzt über den Index ein.
                "DELETE FROM webhook_deliveries WHERE created_at < now() - interval '30 days' AND (delivered_at < now() - interval '30 days' OR created_at < now() - interval '90 days')",
            ] {
                let _ = sqlx::query(q).execute(&cleanup_db).await;
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });

    // Statische Dateien direkt; alles andere (SPA-Routen, „/“) bekommt index.html mit eingesetztem Design.
    // Vorkomprimierte Dateien (.zst/.gz, beim Release erzeugt) werden direkt ausgeliefert – kein
    // Komprimieren der großen JavaScript-Dateien bei jedem Abruf.
    let spa = ServeDir::new(&web_dir)
        .append_index_html_on_directories(false)
        .precompressed_zstd()
        .precompressed_gzip()
        .fallback(get(branding::index).with_state(state.clone()));

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/auth/me", get(auth::me))
        .merge(routes::servers::router())
        .merge(account::router())
        .merge(notify::router())
        .merge(mail::router())
        .merge(routes::subusers::router())
        .merge(routes::backups::router())
        .merge(routes::storage::router())
        .merge(routes::schedules::router())
        .merge(routes::databases::router())
        .merge(routes::nodedb::router())
        .merge(routes::diagnose::router())
        .merge(routes::sleep::router())
        .merge(routes::addons::router())
        .merge(routes::gamemods::router())
        .merge(routes::gemcatalog::router())
        .merge(routes::cms::router())
        .merge(routes::transfer::router())
        .merge(routes::migrate::router())
        .merge(routes::dbbackup::router())
        .merge(routes::usage::router())
        .merge(routes::health::router())
        .merge(routes::privacy::router())
        .merge(routes::trash::router())
        .merge(routes::ports::router())
        .merge(routes::logshare::router())
        .merge(routes::gemswitch::router())
        .merge(routes::split::router())
        .merge(routes::workshop::router())
        .merge(routes::players::router())
        .merge(routes::admin::router())
        .merge(routes::remote::router())
        .merge(routes::join::router())
        .merge(routes::update::router())
        .merge(routes::cpu::router())
        .merge(routes::steam::router())
        .merge(routes::capacity::router())
        .merge(routes::search::router())
        .merge(routes::design::router())
        .merge(setup::router())
        .merge(apikey::router())
        .merge(sso::router())
        .merge(webhooks::router())
        .merge(embed::router())
        .merge(branding::router())
        .merge(demo::router())
        .layer(DefaultBodyLimit::max(17 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), demo::guard))
        .layer(middleware::from_fn(auth::csrf_guard))
        .layer(SetResponseHeaderLayer::if_not_present(header::CACHE_CONTROL, HeaderValue::from_static("no-store")))
        // Ganz außen: CORS-Vorabanfragen beantworten, bevor CSRF greift.
        .layer(middleware::from_fn_with_state(state.clone(), embed::cors));

    let app = Router::new()
        .merge(api)
        .with_state(state)
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::overriding(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN")))
        .layer(SetResponseHeaderLayer::overriding(header::REFERRER_POLICY, HeaderValue::from_static("same-origin")))
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn(cache_assets))
        // Nur den Pfad protokollieren – Query-Strings können Einmal-Tickets enthalten.
        .layer(TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<_>| tracing::info_span!("http", method = %req.method(), path = %log_path(req.uri().path()))));

    let bind = env_or("PANEL_BIND", "127.0.0.1:8080");
    tracing::info!("{} Panel v{} lauscht auf {bind}", nexo_common::PRODUCT_NAME, nexo_common::VERSION);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

/// Pfade mit Einmal-Tokens (Login-Link, Passwort, Einladung, geteiltes Log) ohne Token protokollieren.
fn log_path(path: &str) -> String {
    for p in ["/api/auth/sso/", "/api/join/", "/passwort/", "/einladung/", "/api/logs/", "/api/invites/", "/invite/", "/reset/"] {
        if let Some(i) = path.find(p) {
            return format!("{}{p}…", &path[..i]);
        }
    }
    path.to_string()
}

/// Dateien unter /assets tragen einen Inhalts-Hash im Namen → dürfen dauerhaft im Browser bleiben.
async fn cache_assets(req: axum::extract::Request, next: middleware::Next) -> axum::response::Response {
    let assets = req.uri().path().starts_with("/assets/");
    let mut resp = next.run(req).await;
    if assets && resp.status().is_success() {
        resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    }
    resp
}

async fn health(State(s): State<state::AppState>) -> Json<Value> {
    let db_ok = sqlx::query("SELECT 1").execute(&s.db).await.is_ok();
    Json(json!({ "service": "panel", "version": nexo_common::VERSION, "database": db_ok }))
}

async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}
