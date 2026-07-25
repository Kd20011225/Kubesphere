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

use std::sync::Arc;

use handler::auth::AuthService;
use jwt::JwtAuthority;
use platform_core::CoreState;
use sqlx::PgPool;

/// Run this crate's migrations (own directory; never touches other crates'
/// tables, ADR 0002). `ignore_missing` tolerates sibling crates' migrations
/// that share the single `_sqlx_migrations` table (tenancy, audit, ...).
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator.run(pool).await
}

/// Everything needed to mount the identity routes + providers at startup.
pub struct IdentityBundle {
    pub provider: Arc<service::PgIdentityProvider>,
    pub session: Arc<service::provider::PgSessionStore>,
    pub authz: Arc<service::authorize::PgAuthzDecider>,
    /// The AuthService stored on CoreState behind `Arc<dyn Any>` (ADR 0002:
    /// core must not import identity). Clone-cheap.
    pub auth_service: AuthService,
}

impl IdentityBundle {
    /// Build the bundle from config + a connected pool. Seeds built-in roles.
    pub async fn bootstrap(
        pool: PgPool,
        authority: JwtAuthority,
        oidc: Option<oidc::OidcClient>,
        breakglass_enabled: bool,
        ui_origin: String,
        state_secret: [u8; 32],
    ) -> Result<Self, platform_common::error::AppError> {
        service::seed::seed_builtin(&pool).await?;

        let provider = Arc::new(service::PgIdentityProvider::new(
            pool.clone(),
            authority,
            breakglass_enabled,
        ));
        let session = Arc::new(service::provider::PgSessionStore::new(pool.clone()));
        let authz = Arc::new(service::authorize::PgAuthzDecider::new(pool.clone()));

        let authority_for_auth = provider.authority_handle();
        let auth_service = AuthService {
            oidc,
            authority: authority_for_auth,
            session: session.clone(),
            state_secret: Arc::new(state_secret),
            ui_origin,
            breakglass_enabled,
        };

        Ok(Self {
            provider,
            session,
            authz,
            auth_service,
        })
    }

    /// The auth routes as a `Router<CoreState>` extension (handlers downcast
    /// the AuthService from `state.auth_service`).
    pub fn routes(&self) -> axum::Router<CoreState> {
        handler::auth::routes()
    }

    /// The AuthService boxed for `CoreState::with_auth_service`.
    pub fn auth_service_arc(&self) -> Arc<dyn std::any::Any + Send + Sync> {
        // Box the concrete clone-cheap AuthService inside an Arc so the Any
        // downcast in handlers yields the value type.
        Arc::new(self.auth_service.clone())
    }
}
