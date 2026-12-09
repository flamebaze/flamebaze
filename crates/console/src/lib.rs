pub mod admin_store;
pub mod cli;
pub mod config;
pub mod embed;
pub mod http;

pub use admin_store::AdminStore;
pub use config::ConsoleConfig;

use flamebaze_common::{wait_for_shutdown_signal, AdminAuth, QuotaPolicy};
use http::{create_router, ratelimit::RateLimiter, AppState};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

pub async fn run(
    cfg: ConsoleConfig,
    _quota: Arc<dyn QuotaPolicy>,
    _admin_auth: Arc<dyn AdminAuth>,
) -> anyhow::Result<()> {
    cfg.validate()?;

    let db_path = cfg.data_dir.join("flamebaze.db");
    let store = AdminStore::new(&db_path)?;

    let admin_count = store.count_admins()?;
    if admin_count == 0 {
        eprintln!();
        eprintln!("============================================================");
        eprintln!(" ATTENTION: No admin exists.");
        eprintln!(" Run: flamebaze-console admin create <username>");
        eprintln!("============================================================");
        eprintln!();
        tracing::warn!("No admin exists. Run: flamebaze-console admin create <username>");
    } else {
        tracing::info!(registered_admins = admin_count, "Admin store initialized");
    }

    let state = AppState {
        config: cfg.clone(),
        store,
        rate_limiter: Arc::new(Mutex::new(RateLimiter::new())),
    };

    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port)
        .parse()
        .map_err(|e| anyhow::anyhow!("Invalid bind address: {}", e))?;

    let app = create_router(state);

    tracing::info!(
        service = "flamebaze-console",
        bind = %addr,
        "Console HTTP service starting"
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(wait_for_shutdown_signal())
    .await?;

    tracing::info!(service = "flamebaze-console", "Console shutdown complete");
    Ok(())
}
