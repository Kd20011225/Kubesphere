use sqlx::PgExecutor;
use uuid::Uuid;

use crate::domain::{CreateReservationInput, Reservation};

/// Insert a reservation unless `request_id` already exists.
///
/// `ON CONFLICT DO NOTHING` is the idempotency gate: the first request wins,
/// retries (or concurrent duplicates) get `None` and then read the winner's
/// row. When two transactions race on the same `request_id`, the loser's
/// insert blocks until the winner commits or rolls back, then proceeds — no
/// unique-violation error ever escapes to the caller.
pub async fn insert_if_absent<'e, E>(
    executor: E,
    id: Uuid,
    input: &CreateReservationInput,
) -> sqlx::Result<Option<Reservation>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Reservation>(
        r#"
        INSERT INTO reservations (id, request_id, cluster_id, task_id, cpu)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (request_id) DO NOTHING
        RETURNING id, request_id, cluster_id, task_id, cpu, status,
                  created_at, released_at
        "#,
    )
    .bind(id)
    .bind(&input.request_id)
    .bind(input.cluster_id)
    .bind(&input.task_id)
    .bind(input.cpu)
    .fetch_optional(executor)
    .await
}

pub async fn find_by_request_id<'e, E>(
    executor: E,
    request_id: &str,
) -> sqlx::Result<Option<Reservation>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Reservation>(
        r#"
        SELECT id, request_id, cluster_id, task_id, cpu, status,
               created_at, released_at
        FROM reservations
        WHERE request_id = $1
        "#,
    )
    .bind(request_id)
    .fetch_optional(executor)
    .await
}

pub async fn find_by_id<'e, E>(executor: E, id: Uuid) -> sqlx::Result<Option<Reservation>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Reservation>(
        r#"
        SELECT id, request_id, cluster_id, task_id, cpu, status,
               created_at, released_at
        FROM reservations
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(executor)
    .await
}

/// Transition `active -> released` exactly once. Returns `None` when the row
/// does not exist or is already released, which is how duplicate releases are
/// detected without a separate read.
pub async fn mark_released<'e, E>(executor: E, id: Uuid) -> sqlx::Result<Option<Reservation>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Reservation>(
        r#"
        UPDATE reservations
        SET status = 'released', released_at = now()
        WHERE id = $1 AND status = 'active'
        RETURNING id, request_id, cluster_id, task_id, cpu, status,
                  created_at, released_at
        "#,
    )
    .bind(id)
    .fetch_optional(executor)
    .await
}
