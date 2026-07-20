use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use chrono::{DateTime, Utc};
use platform_common::error::AppError;
use platform_core::extract::{ApiJson, ApiPath};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    domain::{CreateReservationInput, Reservation, ReservationStatus},
    service,
};

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateReservationRequest {
    /// Client-chosen idempotency key. Retrying with the same key and an
    /// identical payload returns the original reservation; reusing the key
    /// with a different payload returns 409 IDEMPOTENCY_CONFLICT.
    pub request_id: String,
    /// Logical task this reservation belongs to.
    pub task_id: String,
    /// Target cluster.
    pub cluster_id: Uuid,
    /// CPUs to reserve; must be greater than 0.
    #[schema(minimum = 1)]
    pub cpu: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReservationResponse {
    pub id: Uuid,
    pub request_id: String,
    pub cluster_id: Uuid,
    pub task_id: String,
    pub cpu: i32,
    pub status: ReservationStatus,
    /// RFC 3339 UTC.
    pub created_at: DateTime<Utc>,
    /// RFC 3339 UTC; present once released.
    #[schema(nullable = false)]
    pub released_at: Option<DateTime<Utc>>,
}

impl From<Reservation> for ReservationResponse {
    fn from(r: Reservation) -> Self {
        Self {
            id: r.id,
            request_id: r.request_id,
            cluster_id: r.cluster_id,
            task_id: r.task_id,
            cpu: r.cpu,
            status: r.status,
            created_at: r.created_at,
            released_at: r.released_at,
        }
    }
}

/// Create a reservation (idempotent via `request_id`).
#[utoipa::path(
    post,
    path = "/api/v1/reservations",
    request_body = CreateReservationRequest,
    responses(
        (status = 201, description = "Reservation created (or identical replay)", body = ReservationResponse),
        (status = 400, description = "Validation error", body = platform_common::error::ErrorBody),
        (status = 404, description = "Cluster not found", body = platform_common::error::ErrorBody),
        (status = 409, description = "Cluster unavailable / insufficient CPU / idempotency-key conflict", body = platform_common::error::ErrorBody),
    ),
    tag = "reservation"
)]
pub async fn create_reservation(
    State(pool): State<PgPool>,
    ApiJson(body): ApiJson<CreateReservationRequest>,
) -> Result<impl IntoResponse, AppError> {
    let reservation = service::reservation::create_reservation(
        &pool,
        CreateReservationInput {
            request_id: body.request_id,
            task_id: body.task_id,
            cluster_id: body.cluster_id,
            cpu: body.cpu,
        },
    )
    .await?;
    // Idempotent replays intentionally also return 201 with the original row:
    // from the client's perspective the request succeeded exactly once.
    Ok((
        StatusCode::CREATED,
        Json(ReservationResponse::from(reservation)),
    ))
}

/// Release a reservation (idempotent: CPU is returned exactly once).
#[utoipa::path(
    post,
    path = "/api/v1/reservations/{id}/release",
    params(("id" = Uuid, Path, description = "Reservation id")),
    responses(
        (status = 200, description = "Reservation released (or already released)", body = ReservationResponse),
        (status = 404, description = "Reservation not found", body = platform_common::error::ErrorBody),
    ),
    tag = "reservation"
)]
pub async fn release_reservation(
    State(pool): State<PgPool>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ReservationResponse>, AppError> {
    let reservation = service::reservation::release_reservation(&pool, id).await?;
    Ok(Json(ReservationResponse::from(reservation)))
}
