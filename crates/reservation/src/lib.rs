//! # Reservation extension
//!
//! A self-contained platform extension (see `docs/adr/0002-core-extension-boundary.md`):
//! it owns its domain model, business rules, transactions and database tables,
//! and exposes its HTTP routes to platform-core via [`routes`]. Platform-core
//! never depends on this crate; the root binary composes them.
//!
//! Layering: handler (HTTP) -> service (business rules + transactions) ->
//! repository (SQL).

pub mod domain;
pub mod handler;
pub mod openapi;
pub mod repository;
pub mod service;

use axum::{Router, routing::get, routing::post};
use sqlx::PgPool;

/// Run this extension's database migrations (its own migration directory —
/// extensions never touch core tables, ADR 0002). `ignore_missing` tolerates
/// sibling crates' migrations that share the single `_sqlx_migrations` table.
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator.run(pool).await
}

/// Mount point for every route of this extension, relative to the API root
/// (platform-core prefixes it with `/api/v1` and also mounts it at the root
/// as a deprecated legacy alias).
pub fn routes<S>(pool: PgPool) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/clusters", post(handler::cluster::create_cluster))
        .route("/clusters/{id}", get(handler::cluster::get_cluster))
        .route(
            "/reservations",
            post(handler::reservation::create_reservation),
        )
        .route(
            "/reservations/{id}/release",
            post(handler::reservation::release_reservation),
        )
        .with_state(pool)
}
