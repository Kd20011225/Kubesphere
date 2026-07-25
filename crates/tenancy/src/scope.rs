//! Tenant-scope resolution (ADR 0001, 0005).
//!
//! The two primitives L4 consumes on every k8s query:
//! - [`visible_namespaces`]: the set of namespaces on a cluster the principal
//!   may see. Empty set for a platform-admin means "all" (returned as `None`).
//! - [`assert_visible`]: a single-namespace gate for get/log/event/reveal;
//!   returns the owning Project on success, or `TenantScopeViolation` (403).
//!
//! Scope is computed by joining the principal's role_bindings (identity's
//! table) to projects. We reach role_bindings via raw SQL here so the tenancy
//! crate does NOT import the identity crate (siblings; ADR 0002 dependency
//! hygiene). The principal carries user_id + group ids; the join matches a
//! binding when the principal is the bound user OR a member of the bound
//! group, and the binding's scope CONTAINS the project.

use platform_common::{error::AppError, principal::Principal};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{domain::Project, repository};

/// `Ok(None)` => the principal may see EVERY namespace on this cluster
/// (platform-admin, or a cluster/workspace-scoped admin with no project
/// narrowing). `Ok(Some(set))` => exactly those namespaces.
pub async fn visible_namespaces(
    pool: &PgPool,
    principal: &Principal,
    cluster_id: Uuid,
) -> Result<Option<Vec<String>>, AppError> {
    // Authoritative platform-admin check: does the principal hold ANY
    // platform-scope binding (cluster_id IS NULL)? If so they see everything.
    // We do NOT trust a principal self-reported flag — the binding rows are
    // the source of truth.
    if is_platform_admin(pool, principal).await? {
        return Ok(None);
    }

    // Namespaces reachable from the principal's bindings on this cluster.
    // A binding matches when it is bound to the principal's user OR to a group
    // the principal is a member of (resolved by name through `groups`), AND its
    // scope CONTAINS the project:
    //   - cluster_id IS NULL (platform scope)  -> every cluster
    //   - cluster_id = this cluster, workspace_id IS NULL  -> whole cluster
    //   - cluster_id = this cluster, project bound        -> that project
    //
    // `principal.groups` carries OIDC group NAMES; role_bindings.group_id is a
    // UUID, so we resolve membership by joining `groups` ON name.
    let rows: Result<Vec<(String,)>, sqlx::Error> = sqlx::query_as(
        r#"SELECT DISTINCT p.namespace
             FROM role_bindings rb
             JOIN projects p
               ON (rb.cluster_id IS NULL OR rb.cluster_id = p.cluster_id)
              AND (rb.workspace_id IS NULL OR rb.workspace_id = p.workspace_id)
              AND (rb.project_id IS NULL OR rb.project_id = p.id)
             LEFT JOIN groups g ON g.id = rb.group_id
            WHERE p.cluster_id = $1
              AND (rb.user_id = $2
                   OR (g.id IS NOT NULL AND g.name = ANY($3::text[])))"#,
    )
    .bind(cluster_id)
    .bind(principal.user_id)
    .bind(&principal.groups)
    .fetch_all(pool)
    .await;

    match rows {
        Ok(rows) => {
            let ns: Vec<String> = rows.into_iter().map(|r| r.0).collect();
            // If a binding has cluster/workspace scope but no project narrowing
            // on this cluster, the JOIN above yields every project's namespace
            // in that scope — which is exactly the "see all my projects"
            // semantics. An empty result means the principal has no reachable
            // project here.
            Ok(Some(ns))
        }
        Err(e) => Err(AppError::Internal(format!(
            "visible_namespaces failed: {e}"
        ))),
    }
}

/// True if the principal holds any platform-scope role binding (cluster_id
/// IS NULL) — i.e. they are a platform administrator who sees all clusters.
async fn is_platform_admin(pool: &PgPool, principal: &Principal) -> Result<bool, AppError> {
    let row: Result<(i64,), sqlx::Error> = sqlx::query_as(
        r#"SELECT COUNT(*) FROM role_bindings rb
             LEFT JOIN groups g ON g.id = rb.group_id
            WHERE rb.cluster_id IS NULL
              AND (rb.user_id = $1
                   OR (g.id IS NOT NULL AND g.name = ANY($2::text[])))"#,
    )
    .bind(principal.user_id)
    .bind(&principal.groups)
    .fetch_one(pool)
    .await;
    match row {
        Ok((n,)) => Ok(n > 0),
        Err(e) => Err(AppError::Internal(format!(
            "platform-admin check failed: {e}"
        ))),
    }
}

/// Resolve the principal's group ids by joining the shared `user_groups`/
/// `groups` tables (identity owns them; tenancy reads them). Returns the
/// project the namespace belongs to, or a tenant violation.
pub async fn assert_visible(
    pool: &PgPool,
    principal: &Principal,
    cluster_id: Uuid,
    namespace: &str,
) -> Result<Project, AppError> {
    // Platform-admin sees everything.
    if is_platform_admin(pool, principal).await? {
        return repository::find_project_by_namespace(pool, cluster_id, namespace)
            .await
            .map_err(|e| AppError::Internal(format!("project lookup failed: {e}")))?
            .ok_or_else(|| {
                AppError::TenantScopeViolation(format!(
                    "namespace {namespace} is not a managed project on this cluster"
                ))
            });
    }

    let visible = visible_namespaces(pool, principal, cluster_id).await?;
    let allowed = visible
        .as_ref()
        .map(|set| set.iter().any(|ns| ns == namespace))
        .unwrap_or(true);
    if !allowed {
        return Err(AppError::TenantScopeViolation(format!(
            "principal {} has no access to namespace {}",
            principal.subject, namespace
        )));
    }
    repository::find_project_by_namespace(pool, cluster_id, namespace)
        .await
        .map_err(|e| AppError::Internal(format!("project lookup failed: {e}")))?
        .ok_or_else(|| {
            AppError::TenantScopeViolation(format!(
                "namespace {namespace} is not a managed project on this cluster"
            ))
        })
}
