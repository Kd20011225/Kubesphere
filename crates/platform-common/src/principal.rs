//! The authenticated identity value object (ADR 0005).
//!
//! `Principal` is deliberately DB-free: it is the result of authenticating a
//! request (OIDC token, break-glass login, or an injected identity in tests),
//! carried through request extensions to handlers. It does NOT touch the
//! database — the platform-core auth middleware produces it; the `identity`
//! crate implements the provider behind the traits in [`crate::auth`].

use uuid::Uuid;

use crate::auth::TenantScope;

/// Where an identity came from.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    /// Authenticated via the configured OIDC provider (Authorization Code +
    /// PKCE). The platform never stores the OIDC password.
    Oidc,
    /// A local break-glass administrator (argon2-hashed). Disabled by default
    /// and intended only for recovery when the IdP is unreachable.
    LocalBreakGlass,
}

/// An authenticated principal. Cheap to clone; lives in request extensions.
///
/// `tenant_scope` is resolved at authentication time from the principal's role
/// bindings and carries the cluster/workspaces/projects the caller may see. An
/// empty `TenantScope` (no cluster bound) is the platform-admin "see everything"
/// sentinel — handlers treat it as unscoped.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct Principal {
    /// Platform user id (from the `users` table).
    pub user_id: Uuid,
    /// OIDC `sub` claim or the local break-glass username.
    pub subject: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub source: IdentitySource,
    /// OIDC group claims; forwarded as Kubernetes impersonation groups when
    /// impersonation is enabled (and used for RBAC binding resolution).
    #[serde(default)]
    pub groups: Vec<String>,
    /// The tenant scope this principal may act within for the current request.
    /// `None` => platform-wide (platform-admin).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_scope: Option<TenantScope>,
    /// Platform-issued access-token id (JWT `jti`). Used for revocation.
    #[serde(skip)]
    pub jti: Option<String>,
}

impl Principal {
    /// True for a platform-wide principal (no tenant narrowing).
    pub fn is_platform_admin(&self) -> bool {
        self.tenant_scope.is_none()
    }

    /// The JWT id, when the principal came from a platform session token.
    pub fn jti(&self) -> Option<&str> {
        self.jti.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_admin_has_no_tenant_scope() {
        let p = Principal {
            user_id: Uuid::new_v4(),
            subject: "admin".into(),
            display_name: "Admin".into(),
            email: None,
            source: IdentitySource::LocalBreakGlass,
            groups: vec![],
            tenant_scope: None,
            jti: Some("jti-1".into()),
        };
        assert!(p.is_platform_admin());
        assert_eq!(p.jti(), Some("jti-1"));
    }

    #[test]
    fn tenant_principal_is_not_admin() {
        let p = Principal {
            user_id: Uuid::new_v4(),
            subject: "dev".into(),
            display_name: "Dev".into(),
            email: None,
            source: IdentitySource::Oidc,
            groups: vec!["team-a".into()],
            tenant_scope: Some(TenantScope::cluster_only(Uuid::new_v4())),
            jti: None,
        };
        assert!(!p.is_platform_admin());
    }
}
