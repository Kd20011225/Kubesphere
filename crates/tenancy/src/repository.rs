//! SQL repository for the tenant hierarchy.

use sqlx::PgExecutor;
use uuid::Uuid;

use crate::domain::{ClusterConnMode, Project, RegisteredCluster, Workspace};

pub async fn insert_cluster<'e, E>(
    executor: E,
    id: Uuid,
    name: &str,
    conn_mode: ClusterConnMode,
    api_endpoint: Option<&str>,
    credential_envelope: Option<&[u8]>,
    kek_id: Option<&str>,
) -> sqlx::Result<RegisteredCluster>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, RegisteredCluster>(
        r#"INSERT INTO registered_clusters
             (id, name, conn_mode, api_endpoint, credential_envelope, kek_id)
           VALUES ($1, $2, $3, $4, $5, $6)
           RETURNING id, name, conn_mode, credential_envelope, kek_id, api_endpoint,
                     health_status, health_checked_at, revoked, created_at, updated_at"#,
    )
    .bind(id)
    .bind(name)
    .bind(conn_mode)
    .bind(api_endpoint)
    .bind(credential_envelope)
    .bind(kek_id)
    .fetch_one(executor)
    .await
}

pub async fn find_cluster_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> sqlx::Result<Option<RegisteredCluster>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, RegisteredCluster>(
        r#"SELECT id, name, conn_mode, credential_envelope, kek_id, api_endpoint,
                  health_status, health_checked_at, revoked, created_at, updated_at
             FROM registered_clusters WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(executor)
    .await
}

pub async fn list_clusters<'e, E>(executor: E) -> sqlx::Result<Vec<RegisteredCluster>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, RegisteredCluster>(
        r#"SELECT id, name, conn_mode, credential_envelope, kek_id, api_endpoint,
                  health_status, health_checked_at, revoked, created_at, updated_at
             FROM registered_clusters ORDER BY created_at"#,
    )
    .fetch_all(executor)
    .await
}

pub async fn insert_workspace<'e, E>(
    executor: E,
    id: Uuid,
    name: &str,
    cluster_id: Uuid,
) -> sqlx::Result<Workspace>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Workspace>(
        r#"INSERT INTO workspaces (id, name, cluster_id)
           VALUES ($1, $2, $3)
           RETURNING id, name, cluster_id, created_at"#,
    )
    .bind(id)
    .bind(name)
    .bind(cluster_id)
    .fetch_one(executor)
    .await
}

pub async fn insert_project<'e, E>(
    executor: E,
    id: Uuid,
    name: &str,
    workspace_id: Uuid,
    cluster_id: Uuid,
    namespace: &str,
) -> sqlx::Result<Project>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Project>(
        r#"INSERT INTO projects (id, name, workspace_id, cluster_id, namespace)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, name, workspace_id, cluster_id, namespace, created_at"#,
    )
    .bind(id)
    .bind(name)
    .bind(workspace_id)
    .bind(cluster_id)
    .bind(namespace)
    .fetch_one(executor)
    .await
}

/// Look up the project that owns a (cluster, namespace) pair.
pub async fn find_project_by_namespace<'e, E>(
    executor: E,
    cluster_id: Uuid,
    namespace: &str,
) -> sqlx::Result<Option<Project>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Project>(
        r#"SELECT id, name, workspace_id, cluster_id, namespace, created_at
             FROM projects WHERE cluster_id = $1 AND namespace = $2"#,
    )
    .bind(cluster_id)
    .bind(namespace)
    .fetch_optional(executor)
    .await
}
