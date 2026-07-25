//! Identity, session and authorization traits (ADR 0002).
//!
//! `platform-core` authenticates and authorizes every request through these
//! traits, which are implemented by the `identity` crate (PostgreSQL-backed).
//! The traits live here so core never imports sqlx for identity concerns —
//! the ADR 0002 "core does not depend on a DB layer" boundary.

use async_trait::async_trait;
use uuid::Uuid;

use crate::{error::AppError, principal::Principal};

/// The cluster/workspaces/projects a principal may act within.
///
/// Semantics:
/// - `cluster_id` always set for a scoped principal.
/// - `workspaces`/`projects` empty => the principal may see the whole cluster
///   at that level (a cluster-admin sees every workspace; a workspace-admin
///   sees every project in their workspace).
/// - `None` at the `Principal` level => platform-wide (platform-admin).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct TenantScope {
    pub cluster_id: Uuid,
    #[serde(default)]
    pub workspaces: Vec<Uuid>,
    #[serde(default)]
    pub projects: Vec<Uuid>,
}

impl TenantScope {
    /// Scope narrowed to a single cluster (cluster-admin: sees all workspaces).
    pub fn cluster_only(cluster_id: Uuid) -> Self {
        Self {
            cluster_id,
            workspaces: vec![],
            projects: vec![],
        }
    }
}

/// A request for an authorization decision.
///
/// `resource` is the Kubernetes resource plural or `*`; `verb` is one of
/// `get|list|create|update|patch|delete|reveal` or `*`. Scope narrowing is
/// resolved from the principal's bindings.
#[derive(Debug, Clone)]
pub struct AuthzRequest<'a> {
    pub cluster_id: Uuid,
    /// Kubernetes namespace, when the request targets a namespaced object.
    pub namespace: Option<&'a str>,
    pub resource: &'a str,
    pub verb: &'a str,
}

/// The outcome of an authorization check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub allowed: bool,
    /// Human-readable reason for audit (e.g. the matching binding, or
    /// "no matching binding"). Never contains sensitive data.
    pub reason: String,
}

impl Decision {
    pub fn allow(reason: impl Into<String>) -> Self {
        Self {
            allowed: true,
            reason: reason.into(),
        }
    }
    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            allowed: false,
            reason: reason.into(),
        }
    }
}

/// Validates a presented credential into a [`Principal`].
///
/// Implementations:
/// - `identity::OidcProvider` — verifies an OIDC ID/access token (or exchanges
///   an authorization code) and resolves the user + tenant scope.
/// - `identity::BreakGlassProvider` — verifies an argon2 password.
#[async_trait]
pub trait IdentityProvider: Send + Sync + 'static {
    /// Validate a bearer token (platform JWT or OIDC token) and return the
    /// resolved principal. `Err(Unauthorized)` on any failure.
    async fn validate_token(&self, token: &str) -> Result<Principal, AppError>;

    /// Resolve a break-glass login. `Err` if break-glass is disabled or the
    /// credentials are wrong.
    async fn resolve_breakglass(&self, user: &str, password: &str) -> Result<Principal, AppError>;
}

/// Tracks revocable sessions (by JWT `jti`) for `/logout` and forced logout.
#[async_trait]
pub trait SessionStore: Send + Sync + 'static {
    async fn is_revoked(&self, jti: &str) -> bool;
    async fn revoke(&self, jti: &str);
}

/// The platform-side authorization engine. A request must pass this AND the
/// operator `KUBE_WRITES_ENABLED` switch to mutate a cluster (the switch is the
/// coarse gate; this is the per-user RBAC gate).
#[async_trait]
pub trait AuthzDecider: Send + Sync + 'static {
    /// Decide whether `principal` may perform `req` on the target resource.
    async fn authorize(&self, principal: &Principal, req: &AuthzRequest<'_>) -> Decision;
}

/// A no-op provider that denies everything. The default in core-only tests and
/// deployments that have not wired an `identity` implementation — so the
/// platform compiles and serves probes without a DB-backed identity crate.
pub struct DenyAllProvider;

#[async_trait]
impl IdentityProvider for DenyAllProvider {
    async fn validate_token(&self, _token: &str) -> Result<Principal, AppError> {
        Err(AppError::Unauthorized(
            "no identity provider configured".into(),
        ))
    }
    async fn resolve_breakglass(
        &self,
        _user: &str,
        _password: &str,
    ) -> Result<Principal, AppError> {
        Err(AppError::Unauthorized("break-glass disabled".into()))
    }
}

#[async_trait]
impl AuthzDecider for DenyAllProvider {
    async fn authorize(&self, _principal: &Principal, _req: &AuthzRequest<'_>) -> Decision {
        Decision::deny("no authorization provider configured")
    }
}

/// A session store that revokes nothing — the default before a real store is
/// wired (tests, core-only).
pub struct NoopSessionStore;

#[async_trait]
impl SessionStore for NoopSessionStore {
    async fn is_revoked(&self, _jti: &str) -> bool {
        false
    }
    async fn revoke(&self, _jti: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deny_all_provider_rejects_everything() {
        let p = DenyAllProvider;
        assert!(p.validate_token("x").await.is_err());
        assert!(p.resolve_breakglass("a", "b").await.is_err());
        let req = AuthzRequest {
            cluster_id: Uuid::new_v4(),
            namespace: None,
            resource: "pods",
            verb: "get",
        };
        let principal = Principal {
            user_id: Uuid::new_v4(),
            subject: "x".into(),
            display_name: "X".into(),
            email: None,
            source: crate::principal::IdentitySource::Oidc,
            groups: vec![],
            tenant_scope: None,
            jti: None,
        };
        assert!(!p.authorize(&principal, &req).await.allowed);
    }

    #[tokio::test]
    async fn noop_session_store_never_revokes() {
        let s = NoopSessionStore;
        assert!(!s.is_revoked("anything").await);
        s.revoke("anything").await;
        assert!(!s.is_revoked("anything").await);
    }
}
