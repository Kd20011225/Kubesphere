//! Platform binary: composes platform-core with its extensions.
//!
//! This is the ONLY place that knows the full extension list — core stays
//! extension-agnostic (ADR 0002).

use std::time::Duration;

use platform_common::config::Config;
use platform_core::{
    CoreState, MiddlewareConfig, kube_channel::KubeChannel, openapi::build_openapi,
};
use sqlx::postgres::PgPoolOptions;
use tracing::info;
use utoipa::OpenApi;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    platform_core::telemetry::init_tracing();

    let config = Config::from_env()?;

    // Install the metrics recorder before anything records a metric.
    let metrics_handle = platform_core::metrics::install();

    let pool = PgPoolOptions::new()
        .max_connections(config.db_max_connections)
        .connect(&config.database_url)
        .await?;
    info!("database connection pool established");

    // Extensions own and run their own migrations.
    reservation::migrate(&pool).await?;
    info!("database migrations applied");

    // Kubernetes channel (M1): in-cluster config first, kubeconfig fallback.
    // The monitor keeps the connectivity state current via watch + backoff.
    let kube = KubeChannel::connect().await;
    kube.spawn_monitor();

    let openapi = build_openapi(vec![
        reservation::openapi::ReservationApiDoc::openapi(),
        kubernetes::openapi::openapi(),
    ]);

    let state = CoreState::new(pool.clone(), metrics_handle)
        .with_kube(kube)
        .with_kube_writes(config.kube_writes_enabled);
    if config.kube_writes_enabled {
        info!("kubernetes writes ENABLED (KUBE_WRITES_ENABLED=true)");
    } else {
        info!("kubernetes writes disabled (read-only mode; set KUBE_WRITES_ENABLED=true to allow)");
    }
    let app = platform_core::build_router(
        state,
        &MiddlewareConfig::from(&config),
        vec![
            reservation::routes(pool.clone()),
            kubernetes::routes(config.kube_writes_enabled),
        ],
        openapi,
    );

    // Optional static console (web/dist). API paths never fall through to it.
    let app = match &config.web_root {
        Some(root) => {
            info!(root, "serving web console");
            platform_core::web::mount_console(app, root)
        }
        None => app,
    };

    platform_core::metrics::spawn_pool_metrics(pool.clone(), Duration::from_secs(15));

    platform_core::serve(app, &config.bind_addr, pool).await
}
