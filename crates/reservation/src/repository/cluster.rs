use sqlx::PgExecutor;
use uuid::Uuid;

use crate::domain::Cluster;

pub async fn insert<'e, E>(
    executor: E,
    id: Uuid,
    name: &str,
    total_cpu: i32,
) -> sqlx::Result<Cluster>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Cluster>(
        r#"
        INSERT INTO clusters (id, name, total_cpu)
        VALUES ($1, $2, $3)
        RETURNING id, name, enabled, draining, healthy, total_cpu, reserved_cpu,
                  created_at, updated_at
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(total_cpu)
    .fetch_one(executor)
    .await
}

pub async fn find_by_id<'e, E>(executor: E, id: Uuid) -> sqlx::Result<Option<Cluster>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Cluster>(
        r#"
        SELECT id, name, enabled, draining, healthy, total_cpu, reserved_cpu,
               created_at, updated_at
        FROM clusters
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(executor)
    .await
}

/// Atomically deduct `cpu` from the cluster's available capacity.
///
/// The `WHERE` clause makes check-and-deduct atomic at the row level: the
/// update only succeeds when the cluster is reservable AND has enough free
/// CPU, so concurrent requests can never oversell. Returns `None` when no
/// row matched (cluster missing, not reservable, or insufficient CPU).
pub async fn try_reserve_cpu<'e, E>(
    executor: E,
    cluster_id: Uuid,
    cpu: i32,
) -> sqlx::Result<Option<Cluster>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Cluster>(
        r#"
        UPDATE clusters
        SET reserved_cpu = reserved_cpu + $2, updated_at = now()
        WHERE id = $1
          AND enabled
          AND healthy
          AND NOT draining
          AND reserved_cpu + $2 <= total_cpu
        RETURNING id, name, enabled, draining, healthy, total_cpu, reserved_cpu,
                  created_at, updated_at
        "#,
    )
    .bind(cluster_id)
    .bind(cpu)
    .fetch_optional(executor)
    .await
}

/// Return `cpu` to the cluster. Returns the number of rows updated; the caller
/// treats `0` as an inconsistency (the cluster must exist via FK). The
/// `reserved_cpu >= 0` CHECK constraint guarantees the balance never goes
/// negative even if invariants were somehow violated.
pub async fn release_cpu<'e, E>(executor: E, cluster_id: Uuid, cpu: i32) -> sqlx::Result<u64>
where
    E: PgExecutor<'e>,
{
    let result = sqlx::query(
        r#"
        UPDATE clusters
        SET reserved_cpu = reserved_cpu - $2, updated_at = now()
        WHERE id = $1
        "#,
    )
    .bind(cluster_id)
    .bind(cpu)
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}
