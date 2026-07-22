//! User/group lookups.

use sqlx::PgExecutor;
use uuid::Uuid;

use crate::domain::{Group, IdentitySource, User};

pub async fn find_user_by_subject<'e, E>(executor: E, subject: &str) -> sqlx::Result<Option<User>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, User>(
        r#"SELECT id, subject, display_name, email, source, password_hash,
                  is_active, created_at, updated_at
             FROM users WHERE subject = $1"#,
    )
    .bind(subject)
    .fetch_optional(executor)
    .await
}

pub async fn find_user_by_id<'e, E>(executor: E, id: Uuid) -> sqlx::Result<Option<User>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, User>(
        r#"SELECT id, subject, display_name, email, source, password_hash,
                  is_active, created_at, updated_at
             FROM users WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(executor)
    .await
}

pub async fn list_user_groups<'e, E>(executor: E, user_id: Uuid) -> sqlx::Result<Vec<Group>>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, Group>(
        r#"SELECT g.id, g.name, g.created_at
             FROM groups g
             JOIN user_groups ug ON ug.group_id = g.id
            WHERE ug.user_id = $1"#,
    )
    .bind(user_id)
    .fetch_all(executor)
    .await
}

/// Insert a user, returning the row. Used by break-glass provisioning and
/// OIDC JIT provisioning (a first-seen OIDC `sub` creates a user row).
pub async fn insert_user<'e, E>(
    executor: E,
    id: Uuid,
    subject: &str,
    display_name: &str,
    email: Option<&str>,
    source: IdentitySource,
    password_hash: Option<&str>,
) -> sqlx::Result<User>
where
    E: PgExecutor<'e>,
{
    sqlx::query_as::<_, User>(
        r#"INSERT INTO users (id, subject, display_name, email, source, password_hash)
           VALUES ($1, $2, $3, $4, $5, $6)
           RETURNING id, subject, display_name, email, source, password_hash,
                     is_active, created_at, updated_at"#,
    )
    .bind(id)
    .bind(subject)
    .bind(display_name)
    .bind(email)
    .bind(source)
    .bind(password_hash)
    .fetch_one(executor)
    .await
}
