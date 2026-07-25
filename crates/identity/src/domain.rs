//! Domain model: identity entities (ADR 0001 platform data).

use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub subject: String,
    pub display_name: String,
    pub email: Option<String>,
    pub source: IdentitySource,
    pub password_hash: Option<String>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
#[sqlx(type_name = "identity_source", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    Oidc,
    LocalBreakglass,
}

impl From<IdentitySource> for platform_common::principal::IdentitySource {
    fn from(s: IdentitySource) -> Self {
        match s {
            IdentitySource::Oidc => Self::Oidc,
            IdentitySource::LocalBreakglass => Self::LocalBreakGlass,
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Role {
    pub id: Uuid,
    pub name: String,
    pub scope_level: RoleScopeLevel,
    pub is_builtin: bool,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
#[sqlx(type_name = "role_scope_level", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum RoleScopeLevel {
    Platform,
    Cluster,
    Workspace,
    Project,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Permission {
    pub id: Uuid,
    pub code: String,
    pub resource: String,
    pub verb: String,
    pub description: Option<String>,
}

/// A row of the joined view used by the RBAC engine: one permission reachable
/// from one binding of the caller.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EffectivePermission {
    pub resource: String,
    pub verb: String,
    /// Scope columns of the binding that granted this permission (for
    /// containment checks in the engine).
    pub cluster_id: Option<Uuid>,
    pub workspace_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
}
