use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use platform_common::error::{AppError, is_unique_violation};

use crate::{
    domain::{Cluster, CreateClusterInput},
    repository,
};

pub async fn create_cluster(pool: &PgPool, input: CreateClusterInput) -> Result<Cluster, AppError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("name must not be empty".to_string()));
    }
    if input.total_cpu <= 0 {
        return Err(AppError::Validation(
            "total_cpu must be greater than 0".to_string(),
        ));
    }

    let id = Uuid::new_v4();
    let cluster = repository::cluster::insert(pool, id, name, input.total_cpu)
        .await
        .map_err(|err| {
            if is_unique_violation(&err) {
                AppError::DuplicateClusterName
            } else {
                AppError::from(err)
            }
        })?;

    info!(cluster_id = %cluster.id, name = %cluster.name, total_cpu = cluster.total_cpu, "cluster created");
    Ok(cluster)
}

pub async fn get_cluster(pool: &PgPool, id: Uuid) -> Result<Cluster, AppError> {
    let cluster = repository::cluster::find_by_id(pool, id)
        .await?
        .ok_or(AppError::ClusterNotFound)?;
    if !cluster.enabled {
        warn!(cluster_id = %id, "queried disabled cluster");
    }
    Ok(cluster)
}
