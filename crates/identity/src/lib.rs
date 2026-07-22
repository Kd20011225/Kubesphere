//! # identity crate (M2, ADR 0001)
//!
//! Platform-owned identity + RBAC, PostgreSQL-backed. Implements the
//! `IdentityProvider` / `SessionStore` / `AuthzDecider` traits declared in
//! `platform-common` (so platform-core consumes identity without a DB import —
//! ADR 0002). Follows the reservation template: migrations + domain +
//! repository + service.
//!
//! OIDC Authorization Code + PKCE (`oidc.rs`) and argon2 break-glass
//! (`breakglass.rs`) resolve external/local credentials into platform
//! `Principal`s; the platform then issues its own short-lived JWT (`jwt.rs`).
//! RBAC decisions come from `service/authorize.rs`.

pub mod breakglass;
pub mod domain;
pub mod handler;
pub mod jwt;
pub mod oidc;
pub mod openapi;
pub mod repository;
pub mod service;

use sqlx::PgPool;

/// Run this crate's migrations (own directory; never touches other crates'
/// tables, ADR 0002).
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}
