use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use chrono::{DateTime, Utc};
use platform_common::error::AppError;
use platform_core::extract::{ApiJson, ApiPath};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    domain::{Cluster, CreateClusterInput},
    service,
};

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateClusterRequest {
    /// Unique cluster name (non-empty after trimming).
    pub name: String,
    /// Total CPU capacity; must be greater than 0.
    #[schema(minimum = 1)]
    pub total_cpu: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ClusterResponse {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub healthy: bool,
    pub draining: bool,
    pub total_cpu: i32,
    pub reserved_cpu: i32,
    /// Computed as `total_cpu - reserved_cpu`; never negative.
    pub available_cpu: i32,
    /// RFC 3339 UTC.
    pub created_at: DateTime<Utc>,
    /// RFC 3339 UTC.
    pub updated_at: DateTime<Utc>,
}

impl From<Cluster> for ClusterResponse {
    fn from(c: Cluster) -> Self {
        let available_cpu = c.available_cpu();
        Self {
            id: c.id,
            name: c.name,
            enabled: c.enabled,
            healthy: c.healthy,
            draining: c.draining,
            total_cpu: c.total_cpu,
            reserved_cpu: c.reserved_cpu,
            available_cpu,
            created_at: c.created_at,
            updated_at: c.updated_at,
        }
    }
}

/// Create a cluster.
#[utoipa::path(
    post,
    path = "/api/v1/clusters",
    request_body = CreateClusterRequest,
    responses(
        (status = 201, description = "Cluster created", body = ClusterResponse),
        (status = 400, description = "Validation error", body = platform_common::error::ErrorBody),
        (status = 409, description = "Cluster name already exists", body = platform_common::error::ErrorBody),
    ),
    tag = "reservation"
)]
pub async fn create_cluster(
    State(pool): State<PgPool>,
    ApiJson(body): ApiJson<CreateClusterRequest>,
) -> Result<impl IntoResponse, AppError> {
    let cluster = service::cluster::create_cluster(
        &pool,
        CreateClusterInput {
            name: body.name,
            total_cpu: body.total_cpu,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(ClusterResponse::from(cluster))))
}

/// Get a cluster with its computed availability view.
#[utoipa::path(
    get,
    path = "/api/v1/clusters/{id}",
    params(("id" = Uuid, Path, description = "Cluster id")),
    responses(
        (status = 200, description = "Cluster with availability", body = ClusterResponse),
        (status = 404, description = "Cluster not found", body = platform_common::error::ErrorBody),
    ),
    tag = "reservation"
)]
pub async fn get_cluster(
    State(pool): State<PgPool>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ClusterResponse>, AppError> {
    let cluster = service::cluster::get_cluster(&pool, id).await?;
    Ok(Json(ClusterResponse::from(cluster)))
}
