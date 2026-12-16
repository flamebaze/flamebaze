pub mod backend;
pub mod config;
pub mod error;
pub mod handlers;
pub mod s3;
pub mod store;

pub use config::StorageConfig;
pub use s3::S3Backend;

use axum::{extract::DefaultBodyLimit, http::StatusCode, routing::get, Router};
use backend::{LocalBackend, StorageBackend};
use flamebaze_common::{wait_for_shutdown_signal, AdminAuth, QuotaPolicy, Unlimited};
use handlers::AppState;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use store::StorageStore;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

async fn healthz() -> (StatusCode, &'static str) {
    (StatusCode::OK, "OK")
}

pub fn create_router_with_state(state: AppState) -> Router {
    // Allow overhead for multipart/related headers & metadata JSON; exact payload size
    // is enforced against `max_file_size_bytes` inside the upload handler.
    let body_limit = state
        .config
        .max_file_size_bytes
        .saturating_add(1024 * 1024)
        .min(usize::MAX as u64) as usize;
    Router::new()
        .route("/healthz", get(healthz))
        .route(
            "/v0/b",
            get(handlers::list_buckets).post(handlers::create_bucket),
        )
        .route(
            "/v0/b/:bucket/o",
            get(handlers::list_objects).post(handlers::upload_object),
        )
        .route(
            "/v0/b/:bucket/o/*object",
            get(handlers::get_object)
                .patch(handlers::patch_object_metadata)
                .put(handlers::put_object_metadata)
                .delete(handlers::delete_object),
        )
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub fn create_router() -> Router {
    let config = StorageConfig::default();
    let storage_dir = Path::new(&config.data_dir).join("storage");
    let store = StorageStore::open_in_memory().expect("in-memory storage store");
    let backend = Arc::new(LocalBackend::new(storage_dir.join("blobs")).expect("local backend"));
    let state = AppState {
        config,
        store,
        backend,
        quota: Arc::new(Unlimited),
    };
    create_router_with_state(state)
}

pub async fn run(
    cfg: StorageConfig,
    quota: Arc<dyn QuotaPolicy>,
    _admin_auth: Arc<dyn AdminAuth>,
) -> anyhow::Result<()> {
    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port)
        .parse()
        .map_err(|e| anyhow::anyhow!("Invalid bind address: {}", e))?;

    let storage_dir = Path::new(&cfg.data_dir).join("storage");
    let store = StorageStore::open(storage_dir.join("storage.db"))?;
    let backend: Arc<dyn StorageBackend> = match cfg.provider.trim().to_ascii_lowercase().as_str() {
        "local" | "" => Arc::new(LocalBackend::new(storage_dir.join("blobs"))?),
        "s3" | "r2" => Arc::new(S3Backend::from_config(&cfg)?),
        other => anyhow::bail!("Unsupported storage provider '{}'", other),
    };

    let state = AppState {
        config: cfg,
        store,
        backend,
        quota,
    };
    let app = create_router_with_state(state);

    tracing::info!(
        service = "flamebaze-storage",
        bind = %addr,
        "Service HTTP listener starting"
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(wait_for_shutdown_signal())
        .await?;

    tracing::info!(service = "flamebaze-storage", "Service shutdown complete");
    Ok(())
}
