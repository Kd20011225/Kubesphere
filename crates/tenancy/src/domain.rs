//! Domain model: the tenant hierarchy (ADR 0001).

use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RegisteredCluster {
    pub id: Uuid,
    pub name: String,
    pub conn_mode: ClusterConnMode,
    pub credential_envelope: Option<Vec<u8>>,
    pub kek_id: Option<String>,
    pub api_endpoint: Option<String>,
    pub health_status: ClusterHealth,
    pub health_checked_at: Option<DateTime<Utc>>,
    pub revoked: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
#[sqlx(type_name = "cluster_conn_mode", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ClusterConnMode {
    DirectKubeconfig,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
#[sqlx(type_name = "cluster_health", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ClusterHealth {
    Healthy,
    Degraded,
    Disconnected,
    Unknown,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub cluster_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// A project is a Kubernetes namespace within a workspace.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub workspace_id: Uuid,
    pub cluster_id: Uuid,
    pub namespace: String,
    pub created_at: DateTime<Utc>,
}
