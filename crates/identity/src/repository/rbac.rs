//! RBAC lookups: effective permissions for a caller, and session revocation.

use sqlx::PgExecutor;
use uuid::Uuid;

use crate::domain::EffectivePermission;

/// Every (resource, verb) reachable from the caller's bindings, each carrying
/// the scope columns of the binding that granted it. The engine then keeps
/// only those whose scope CONTAINS the request target.
///
/// Bindings match when the caller is the bound user OR a member of the bound
/// group. We pass the caller's group ids explicitly (resolved upstream) to
/// keep this a single self-contained query.
pub async fn effective_permissions_for<'e, E>(
    executor: E,
    user_id: Uuid,
    group_ids: &[Uuid],
) -> sqlx::Result<Vec<EffectivePermission>>
where
    E: PgExecutor<'e>,
{
    // `= ANY($2::uuid[])` is the clean way to test membership against a Vec in
    // one parameter; an empty array matches nothing.
    sqlx::query_as::<_, EffectivePermission>(
        r#"SELECT p.resource      AS resource,
                  p.verb          AS verb,
                  rb.cluster_id   AS cluster_id,
                  rb.workspace_id AS workspace_id,
                  rb.project_id   AS project_id
             FROM role_bindings rb
             JOIN role_permissions rp ON rp.role_id = rb.role_id
             JOIN permissions p       ON p.id = rp.permission_id
            WHERE rb.user_id = $1
               OR rb.group_id = ANY($2)"#,
    )
    .bind(user_id)
    .bind(group_ids)
    .fetch_all(executor)
    .await
}

pub async fn is_session_revoked<'e, E>(executor: E, jti: &str) -> sqlx::Result<bool>
where
    E: PgExecutor<'e>,
{
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM revoked_sessions WHERE jti = $1")
        .bind(jti)
        .fetch_one(executor)
        .await?;
    Ok(row.0 > 0)
}

pub async fn revoke_session<'e, E>(
    executor: E,
    jti: &str,
    expires_at: chrono::DateTime<chrono::Utc>,
) -> sqlx::Result<()>
where
    E: PgExecutor<'e>,
{
    sqlx::query(
        r#"INSERT INTO revoked_sessions (jti, expires_at)
           VALUES ($1, $2)
           ON CONFLICT (jti) DO NOTHING"#,
    )
    .bind(jti)
    .bind(expires_at)
    .execute(executor)
    .await?;
    Ok(())
}

/// Delete expired revocation entries (GC). Returns the number removed.
pub async fn gc_revoked_sessions<'e, E>(executor: E) -> sqlx::Result<u64>
where
    E: PgExecutor<'e>,
{
    let res = sqlx::query("DELETE FROM revoked_sessions WHERE expires_at < now()")
        .execute(executor)
        .await?;
    Ok(res.rows_affected())
}
