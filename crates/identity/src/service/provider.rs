//! PostgreSQL-backed identity provider + session store (ADR 0005).
//!
//! - `validate_token`: verifies the platform-issued JWT (signature, expiry,
//!   issuer), checks revocation via the session store, resolves the user row +
//!   groups, and returns a `Principal`. The tenant scope is left to the
//!   tenancy layer (resolved per-request in L2/L4); here we return a platform-
//!   wide principal and the finer gate narrows later.
//! - `resolve_breakglass`: argon2-verifies, only when break-glass is enabled.

use async_trait::async_trait;
use platform_common::{
    auth::{IdentityProvider, SessionStore},
    error::AppError,
    principal::{IdentitySource, Principal},
};
use sqlx::PgPool;
use std::sync::Arc;

use crate::{breakglass, jwt::JwtAuthority, repository};

pub struct PgIdentityProvider {
    pool: PgPool,
    authority: Arc<JwtAuthority>,
    breakglass_enabled: bool,
}

impl PgIdentityProvider {
    pub fn new(pool: PgPool, authority: JwtAuthority, breakglass_enabled: bool) -> Self {
        Self {
            pool,
            authority: Arc::new(authority),
            breakglass_enabled,
        }
    }

    /// Shared handle to the JWT authority (the auth routes use it to issue).
    pub fn authority_handle(&self) -> Arc<JwtAuthority> {
        self.authority.clone()
    }
}

#[async_trait]
impl IdentityProvider for PgIdentityProvider {
    async fn validate_token(&self, token: &str) -> Result<Principal, AppError> {
        let claims = self.authority.validate(token)?;
        // Revocation check: a logged-out token's jti is in revoked_sessions.
        if repository::is_session_revoked(&self.pool, &claims.jti)
            .await
            .map_err(|e| AppError::Internal(format!("revocation check failed: {e}")))?
        {
            return Err(AppError::Unauthorized("session revoked".into()));
        }
        // Resolve the user row (the uid claim is authoritative). The OIDC sub
        // is stored on the user row at JIT-provision time.
        let uid = claims
            .uid
            .parse::<uuid::Uuid>()
            .map_err(|_| AppError::Unauthorized("malformed uid claim".into()))?;
        let user = repository::find_user_by_id(&self.pool, uid)
            .await
            .map_err(|e| AppError::Internal(format!("user lookup failed: {e}")))?
            .ok_or_else(|| AppError::Unauthorized("unknown user".into()))?;
        if !user.is_active {
            return Err(AppError::Unauthorized("user disabled".into()));
        }
        let principal = Principal {
            user_id: user.id,
            subject: user.subject,
            display_name: user.display_name,
            email: user.email,
            source: user.source.into(),
            groups: claims.groups,
            // tenant_scope resolved at request time by the tenancy layer.
            tenant_scope: None,
            jti: Some(claims.jti),
        };
        Ok(principal)
    }

    async fn resolve_breakglass(&self, user: &str, password: &str) -> Result<Principal, AppError> {
        if !self.breakglass_enabled {
            return Err(AppError::Unauthorized("break-glass disabled".into()));
        }
        let row = repository::find_user_by_subject(&self.pool, user)
            .await
            .map_err(|e| AppError::Internal(format!("user lookup failed: {e}")))?
            .ok_or_else(|| AppError::Unauthorized("unknown break-glass user".into()))?;
        let phc = row
            .password_hash
            .as_ref()
            .ok_or_else(|| AppError::Unauthorized("user has no local password".into()))?;
        breakglass::verify_password(password, phc)?;
        if !row.is_active {
            return Err(AppError::Unauthorized("user disabled".into()));
        }
        Ok(Principal {
            user_id: row.id,
            subject: row.subject,
            display_name: row.display_name,
            email: row.email,
            source: IdentitySource::LocalBreakGlass,
            groups: vec![],
            tenant_scope: None,
            jti: None,
        })
    }
}

/// PG-backed session store: revoked_sessions table.
pub struct PgSessionStore {
    pool: PgPool,
}

impl PgSessionStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SessionStore for PgSessionStore {
    async fn is_revoked(&self, jti: &str) -> bool {
        repository::is_session_revoked(&self.pool, jti)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = ?e, "revocation lookup failed; failing open=false");
                false
            })
    }

    async fn revoke(&self, jti: &str) {
        // TTL bookkeeping: revoke for the access-token lifetime so the row
        // is GC'd after the token would have expired anyway.
        let expires_at =
            chrono::Utc::now() + chrono::Duration::seconds(crate::jwt::ACCESS_TOKEN_TTL);
        if let Err(e) = repository::revoke_session(&self.pool, jti, expires_at).await {
            tracing::warn!(error = ?e, "failed to record session revocation");
        }
    }
}
