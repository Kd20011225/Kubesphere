//! # tenancy crate (M2, ADR 0001)
//!
//! Platform-owned tenant hierarchy: registered_clusters → workspaces →
//! projects (= Kubernetes namespaces), plus project quotas. The
//! tenant-scope service (`scope.rs`) is the primitive L4's tenant filtering
//! consumes on every Kubernetes query. It reads the identity crate's
//! `role_bindings`/`groups` tables via raw SQL so the two sibling crates stay
//! decoupled (ADR 0002).

pub mod domain;
pub mod repository;
pub mod scope;

use sqlx::PgPool;

/// Run this crate's migrations. `ignore_missing` is set so this crate's
/// migrator tolerates other crates' migrations that share the single
/// `_sqlx_migrations` table in the same database (identity, audit, ...).
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator.run(pool).await
}
