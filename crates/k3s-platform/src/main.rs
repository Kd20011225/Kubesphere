//! Platform binary: composes platform-core with its extensions.
//!
//! This is the ONLY place that knows the full extension list — core stays
//! extension-agnostic (ADR 0002).

use std::time::Duration;

use platform_common::config::Config;
use platform_core::{CoreState, MiddlewareConfig, openapi::build_openapi};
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

    let openapi = build_openapi(vec![reservation::openapi::ReservationApiDoc::openapi()]);

    let state = CoreState::new(pool.clone(), metrics_handle);
    let app = platform_core::build_router(
        state,
        &MiddlewareConfig::from(&config),
        vec![reservation::routes(pool.clone())],
        openapi,
    );

    platform_core::metrics::spawn_pool_metrics(pool.clone(), Duration::from_secs(15));

    platform_core::serve(app, &config.bind_addr, pool).await
}
