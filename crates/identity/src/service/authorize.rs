//! The platform-side RBAC engine (ADR 0005).
//!
//! `authorize()` resolves the caller's effective permissions and keeps only
//! those whose binding scope CONTAINS the request target, then matches the
//! requested (resource, verb) — `*` is a wildcard on either field.
//!
//! Scope containment at this layer is cluster-level:
//! - a binding with `cluster_id = NULL` (platform scope) applies to every
//!   cluster;
//! - a binding with `cluster_id = Some(c)` applies only when `c == req.cluster_id`
//!   OR when the principal's resolved tenant scope already restricts them to
//!   that cluster.
//!
//! Finer workspace/project containment (namespace -> project) is enforced by
//! the tenancy layer (`visible_namespaces` / `assert_visible`) which knows the
//! namespace-to-project mapping. The two layers compose: a request must pass
//! BOTH this coarse RBAC gate and the tenant-scope gate.

use async_trait::async_trait;
use platform_common::{
    auth::{AuthzDecider, AuthzRequest, Decision},
    principal::Principal,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::repository;

/// PostgreSQL-backed RBAC decider.
pub struct PgAuthzDecider {
    pool: PgPool,
}

impl PgAuthzDecider {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AuthzDecider for PgAuthzDecider {
    async fn authorize(&self, principal: &Principal, req: &AuthzRequest<'_>) -> Decision {
        match authorize(&self.pool, principal, req).await {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = ?e, "rbac decision error; failing closed");
                Decision::deny("authorization backend unavailable")
            }
        }
    }
}

pub async fn authorize(
    pool: &PgPool,
    principal: &Principal,
    req: &AuthzRequest<'_>,
) -> Result<Decision, sqlx::Error> {
    // 1. Resolve the caller's group ids (needed by the effective-permissions
    //    query). A user with no groups still gets their direct bindings.
    let groups = repository::list_user_groups(pool, principal.user_id).await?;
    let group_ids: Vec<Uuid> = groups.iter().map(|g| g.id).collect();

    // 2. Effective permissions reachable from any matching binding.
    let perms = repository::effective_permissions_for(pool, principal.user_id, &group_ids).await?;

    // 3. Keep permissions whose binding scope contains the request cluster.
    //    A platform-admin's principal may also carry no tenant_scope; their
    //    platform-scoped bindings (cluster_id NULL) pass trivially.
    for p in &perms {
        if !scope_contains_cluster(p.cluster_id, req.cluster_id, principal) {
            continue;
        }
        if resource_matches(&p.resource, req.resource) && verb_matches(&p.verb, req.verb) {
            return Ok(Decision::allow(format!(
                "granted by permission {}/{}",
                p.resource, p.verb
            )));
        }
    }
    Ok(Decision::deny(format!(
        "no permission {}/{} on cluster {}",
        req.resource, req.verb, req.cluster_id
    )))
}

/// Does the binding's scope (cluster_id, possibly NULL) contain the requested
/// cluster? Platform scope (NULL) contains everything. If the principal's
/// resolved tenant scope already pins a cluster, the binding must match it.
fn scope_contains_cluster(
    binding_cluster: Option<Uuid>,
    req_cluster: Uuid,
    principal: &Principal,
) -> bool {
    match binding_cluster {
        None => true, // platform-scoped binding applies everywhere
        Some(c) => {
            if c == req_cluster {
                return true;
            }
            // If the principal is pinned to a single cluster by tenant scope,
            // a binding on exactly that cluster also counts.
            principal
                .tenant_scope
                .as_ref()
                .is_some_and(|s| s.cluster_id == c && c == req_cluster)
        }
    }
}

fn resource_matches(granted: &str, requested: &str) -> bool {
    granted == "*" || granted == requested
}

fn verb_matches(granted: &str, requested: &str) -> bool {
    granted == "*" || granted == requested
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_resource_matches_anything() {
        assert!(resource_matches("*", "secrets"));
        assert!(resource_matches("secrets", "secrets"));
        assert!(!resource_matches("pods", "secrets"));
    }

    #[test]
    fn wildcard_verb_matches_anything() {
        assert!(verb_matches("*", "reveal"));
        assert!(verb_matches("get", "get"));
        assert!(!verb_matches("get", "list"));
    }
}
