//! Idempotent seed of built-in roles + permissions (run at startup). The
//! platform's RBAC engine works off whatever rows exist; the built-ins give a
//! sane default power model:
//!
//! - `platform-admin`   — `*`/`*`, platform scope.
//! - `cluster-admin`    — `*`/`*`, cluster scope.
//! - `workspace-admin`  — `*`/`*`, workspace scope.
//! - `project-developer`— workloads + config CRUD, project scope.
//! - `project-viewer`   — `get`/`list` everywhere, project scope.
//!
//! Custom roles are operator-created via the API.

use chrono::Utc;
use platform_common::error::AppError;
use sqlx::PgPool;
use uuid::Uuid;

use crate::domain::{IdentitySource, RoleScopeLevel};

/// Deterministic UUIDs for built-in rows so re-running is idempotent and so
/// tests/fixtures can reference them by name.
mod builtin_ids {
    use uuid::Uuid;
    pub fn v5(name: &str) -> Uuid {
        Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes())
    }
    pub const NAMESPACE: &str = "k3s-platform:builtin:";
    pub fn role(name: &str) -> Uuid {
        v5(&format!("{NAMESPACE}role:{name}"))
    }
    pub fn permission(code: &str) -> Uuid {
        v5(&format!("{NAMESPACE}permission:{code}"))
    }
}

pub async fn seed_builtin(pool: &PgPool) -> Result<(), AppError> {
    // Permissions: a compact power set. `*` matches any resource/verb.
    let permissions: &[(&str, &str, &str)] = &[
        ("k8s.any.any", "*", "*"),
        ("k8s.any.read", "*", "get"),
        ("k8s.any.list", "*", "list"),
        ("k8s.workloads.crud", "workloads", "*"),
        ("k8s.config.crud", "configmaps", "*"),
        ("k8s.network.crud", "network", "*"),
        ("k8s.storage.crud", "storage", "*"),
        ("k8s.namespaces.crud", "namespaces", "*"),
        ("k8s.nodes.read", "nodes", "get"),
        ("k8s.secrets.reveal", "secrets", "reveal"),
        ("k8s.secrets.manage", "secrets", "*"),
        ("platform.admin", "platform", "*"),
    ];
    for (code, resource, verb) in permissions {
        let id = builtin_ids::permission(code);
        sqlx::query(
            r#"INSERT INTO permissions (id, code, resource, verb)
               VALUES ($1, $2, $3, $4)
               ON CONFLICT (code) DO NOTHING"#,
        )
        .bind(id)
        .bind(code)
        .bind(resource)
        .bind(verb)
        .execute(pool)
        .await
        .map_err(|e| AppError::Internal(format!("seed permission failed: {e}")))?;
    }

    // Built-in roles, each wired to a permission set.
    let roles: &[(&str, RoleScopeLevel, &[&str])] = &[
        (
            "platform-admin",
            RoleScopeLevel::Platform,
            &["k8s.any.any", "platform.admin"],
        ),
        ("cluster-admin", RoleScopeLevel::Cluster, &["k8s.any.any"]),
        (
            "workspace-admin",
            RoleScopeLevel::Workspace,
            &["k8s.any.any"],
        ),
        (
            "project-developer",
            RoleScopeLevel::Project,
            &[
                "k8s.workloads.crud",
                "k8s.config.crud",
                "k8s.network.crud",
                "k8s.storage.crud",
            ],
        ),
        (
            "project-viewer",
            RoleScopeLevel::Project,
            &["k8s.any.read", "k8s.any.list"],
        ),
    ];

    for (name, scope, perms) in roles {
        let role_id = builtin_ids::role(name);
        sqlx::query(
            r#"INSERT INTO roles (id, name, scope_level, is_builtin, description)
               VALUES ($1, $2, $3, TRUE, $4)
               ON CONFLICT (name) DO NOTHING"#,
        )
        .bind(role_id)
        .bind(name)
        .bind(*scope)
        .bind(format!("built-in {name} role"))
        .execute(pool)
        .await
        .map_err(|e| AppError::Internal(format!("seed role failed: {e}")))?;

        for code in *perms {
            let perm_id = builtin_ids::permission(code);
            sqlx::query(
                r#"INSERT INTO role_permissions (role_id, permission_id)
                   VALUES ($1, $2)
                   ON CONFLICT DO NOTHING"#,
            )
            .bind(role_id)
            .bind(perm_id)
            .execute(pool)
            .await
            .map_err(|e| AppError::Internal(format!("seed role_permissions failed: {e}")))?;
        }
    }

    Ok(())
}

/// Provision a break-glass administrator user idempotently: creates the user
/// row with an argon2 hash of the given password. Returns the user id. Only
/// call when break-glass is enabled and a bootstrap admin is desired.
pub async fn provision_breakglass_admin(
    pool: &PgPool,
    username: &str,
    password: &str,
) -> Result<Uuid, AppError> {
    let id = builtin_ids::v5(&format!(
        "{}:breakglass:{}",
        builtin_ids::NAMESPACE,
        username
    ));
    let hash = crate::breakglass::hash_password(password)?;
    let now = Utc::now();
    sqlx::query(
        r#"INSERT INTO users (id, subject, display_name, source, password_hash, created_at, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $6)
           ON CONFLICT (subject) DO UPDATE SET password_hash = EXCLUDED.password_hash,
                                              updated_at = EXCLUDED.updated_at"#,
    )
    .bind(id)
    .bind(username)
    .bind(username)
    .bind(IdentitySource::LocalBreakglass)
    .bind(&hash)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| AppError::Internal(format!("provision break-glass failed: {e}")))?;
    Ok(id)
}
