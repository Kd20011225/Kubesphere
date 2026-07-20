use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use platform_common::{
    error::{AppError, is_foreign_key_violation},
    idempotency,
};

use crate::{
    domain::{CreateReservationInput, Reservation},
    repository,
};

/// Create a reservation, atomically deducting CPU from the cluster.
///
/// Flow (single transaction — no partial writes possible):
/// 1. Insert the reservation with `ON CONFLICT (request_id) DO NOTHING`.
///    - Won the race  -> we own this request_id and must deduct CPU.
///    - Lost the race -> a previous request with this id already ran; read
///      and return its row without touching CPU (idempotent replay).
/// 2. Deduct CPU with a single conditional UPDATE that re-checks cluster
///    state and capacity atomically. On failure, roll back the insert and
///    classify the error with a plain read (404 / 409 unavailable / 409
///    insufficient).
pub async fn create_reservation(
    pool: &PgPool,
    input: CreateReservationInput,
) -> Result<Reservation, AppError> {
    if input.request_id.trim().is_empty() {
        return Err(AppError::Validation(
            "request_id must not be empty".to_string(),
        ));
    }
    if input.task_id.trim().is_empty() {
        return Err(AppError::Validation(
            "task_id must not be empty".to_string(),
        ));
    }
    if input.cpu <= 0 {
        return Err(AppError::Validation(
            "cpu must be greater than 0".to_string(),
        ));
    }

    let mut tx = pool.begin().await?;

    // The reservations table's only FK is cluster_id, so a 23503 here means
    // the target cluster does not exist.
    let inserted = repository::reservation::insert_if_absent(&mut *tx, Uuid::new_v4(), &input)
        .await
        .map_err(|err| {
            if is_foreign_key_violation(&err) {
                AppError::ClusterNotFound
            } else {
                AppError::from(err)
            }
        })?;

    let Some(reservation) = inserted else {
        // The idempotency key already exists. Same payload -> replay the
        // original reservation unchanged; different payload -> 409, rolling
        // back this transaction (ADR 0004).
        let existing = repository::reservation::find_by_request_id(&mut *tx, &input.request_id)
            .await?
            .ok_or_else(|| {
                AppError::Internal("request_id conflicted but no reservation row found".to_string())
            })?;
        let matches_payload = input.matches(&existing);
        let replay = idempotency::resolve_replay(existing, matches_payload, &input.request_id)?;
        tx.commit().await?;
        let existing = replay.into_inner();
        info!(
            reservation_id = %existing.id,
            request_id = %existing.request_id,
            "duplicate request_id with identical payload; returning existing reservation"
        );
        return Ok(existing);
    };

    match repository::cluster::try_reserve_cpu(&mut *tx, input.cluster_id, input.cpu).await? {
        Some(cluster) => {
            tx.commit().await?;
            info!(
                reservation_id = %reservation.id,
                request_id = %reservation.request_id,
                cluster_id = %cluster.id,
                cpu = reservation.cpu,
                reserved_cpu = cluster.reserved_cpu,
                "reservation created"
            );
            Ok(reservation)
        }
        None => {
            // The UPDATE matched nothing. Roll back the reservation insert by
            // dropping the transaction, then classify the failure.
            let cluster = repository::cluster::find_by_id(&mut *tx, input.cluster_id).await?;
            let err = match cluster {
                None => AppError::ClusterNotFound,
                Some(c) if !c.is_reservable() => {
                    warn!(
                        cluster_id = %c.id,
                        enabled = c.enabled,
                        healthy = c.healthy,
                        draining = c.draining,
                        "reservation rejected: cluster unavailable"
                    );
                    AppError::ClusterUnavailable {
                        request_id: input.request_id.clone(),
                    }
                }
                Some(c) => {
                    warn!(
                        cluster_id = %c.id,
                        available_cpu = c.available_cpu(),
                        requested_cpu = input.cpu,
                        "reservation rejected: insufficient CPU"
                    );
                    AppError::InsufficientResource {
                        request_id: input.request_id.clone(),
                    }
                }
            };
            Err(err) // tx rolls back on drop: nothing is persisted
        }
    }
}

/// Release a reservation, returning its CPU to the cluster exactly once.
///
/// The conditional `UPDATE ... WHERE status = 'active'` is the single point
/// of transition; concurrent or repeated releases see `None` and fall back to
/// returning the already-released row (idempotent) without returning CPU again.
pub async fn release_reservation(pool: &PgPool, id: Uuid) -> Result<Reservation, AppError> {
    let mut tx = pool.begin().await?;

    match repository::reservation::mark_released(&mut *tx, id).await? {
        Some(reservation) => {
            let updated =
                repository::cluster::release_cpu(&mut *tx, reservation.cluster_id, reservation.cpu)
                    .await?;
            if updated == 0 {
                // FK guarantees the cluster exists; treat as a bug, roll back.
                return Err(AppError::Internal(format!(
                    "cluster {} missing while releasing reservation {}",
                    reservation.cluster_id, reservation.id
                )));
            }
            tx.commit().await?;
            info!(
                reservation_id = %reservation.id,
                cluster_id = %reservation.cluster_id,
                cpu = reservation.cpu,
                "reservation released"
            );
            Ok(reservation)
        }
        None => {
            // Already released -> idempotent success; missing -> 404.
            let existing = repository::reservation::find_by_id(&mut *tx, id)
                .await?
                .ok_or(AppError::ReservationNotFound)?;
            tx.commit().await?;
            info!(reservation_id = %existing.id, "release replayed; already released");
            Ok(existing)
        }
    }
}
