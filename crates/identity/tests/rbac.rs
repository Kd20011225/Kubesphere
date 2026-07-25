//! RBAC engine integration tests: seed users/roles/bindings, assert the
//! allow/deny matrix across the four scope levels.
//!
//! Uses #[sqlx::test] (per-test DB with identity migrations auto-applied).

use identity::{
    domain::{IdentitySource, RoleScopeLevel},
    repository,
    service::{authorize::authorize, seed::seed_builtin},
};
use platform_common::{
    auth::{AuthzRequest, Decision},
    principal::{IdentitySource as PrincipalSource, Principal},
};
use sqlx::PgPool;
use uuid::Uuid;

async fn seed_role(
    pool: &PgPool,
    name: &str,
    scope: RoleScopeLevel,
    perms: &[(&str, &str)],
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO roles (id, name, scope_level) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(name)
        .bind(scope)
        .execute(pool)
        .await
        .unwrap();
    for (resource, verb) in perms {
        let pid = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO permissions (id, code, resource, verb) VALUES ($1, $2, $3, $4)
             ON CONFLICT (resource, verb) DO NOTHING",
        )
        .bind(pid)
        .bind(format!("{resource}.{verb}"))
        .bind(resource)
        .bind(verb)
        .execute(pool)
        .await
        .unwrap();
        // link (look up the permission id by resource+verb since ON CONFLICT may have skipped insert)
        let row: (Uuid,) =
            sqlx::query_as("SELECT id FROM permissions WHERE resource=$1 AND verb=$2")
                .bind(resource)
                .bind(verb)
                .fetch_one(pool)
                .await
                .unwrap();
        sqlx::query("INSERT INTO role_permissions (role_id, permission_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(row.0)
            .execute(pool)
            .await
            .unwrap();
    }
    id
}

async fn seed_user(pool: &PgPool, subject: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, subject, display_name, source) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(subject)
        .bind(subject)
        .bind(IdentitySource::Oidc)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn bind_user_to_role(
    pool: &PgPool,
    user_id: Uuid,
    role_id: Uuid,
    cluster_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    project_id: Option<Uuid>,
) {
    sqlx::query(
        "INSERT INTO role_bindings (id, role_id, user_id, cluster_id, workspace_id, project_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::new_v4())
    .bind(role_id)
    .bind(user_id)
    .bind(cluster_id)
    .bind(workspace_id)
    .bind(project_id)
    .execute(pool)
    .await
    .unwrap();
}

fn principal_for(user_id: Uuid) -> Principal {
    Principal {
        user_id,
        subject: format!("user-{user_id}"),
        display_name: "test".into(),
        email: None,
        source: PrincipalSource::Oidc,
        groups: vec![],
        tenant_scope: None,
        jti: None,
    }
}

#[sqlx::test]
async fn platform_admin_via_builtin_sees_everything(pool: PgPool) {
    seed_builtin(&pool).await.unwrap();
    let user = seed_user(&pool, "platform-admin-user").await;
    let admin_role = role_id_by_name(&pool, "platform-admin").await;
    bind_user_to_role(&pool, user, admin_role, None, None, None).await;

    let cluster = Uuid::new_v4();
    let req = AuthzRequest {
        cluster_id: cluster,
        namespace: Some("any-ns"),
        resource: "secrets",
        verb: "reveal",
    };
    let d = authorize(&pool, &principal_for(user), &req).await.unwrap();
    assert!(d.allowed, "{}", d.reason);

    let req2 = AuthzRequest {
        cluster_id: cluster,
        namespace: None,
        resource: "nodes",
        verb: "get",
    };
    let d2 = authorize(&pool, &principal_for(user), &req2).await.unwrap();
    assert!(d2.allowed);
}

#[sqlx::test]
async fn no_binding_is_denied(pool: PgPool) {
    seed_builtin(&pool).await.unwrap();
    let user = seed_user(&pool, "nobody").await;
    let cluster = Uuid::new_v4();
    let req = AuthzRequest {
        cluster_id: cluster,
        namespace: Some("ns"),
        resource: "pods",
        verb: "get",
    };
    let d = authorize(&pool, &principal_for(user), &req).await.unwrap();
    assert!(!d.allowed);
}

#[sqlx::test]
async fn cluster_scoped_role_applies_only_within_cluster(pool: PgPool) {
    seed_builtin(&pool).await.unwrap();
    let user = seed_user(&pool, "cluster-admin-a").await;
    let cluster_a = Uuid::new_v4();
    let cluster_b = Uuid::new_v4();
    let role = role_id_by_name(&pool, "cluster-admin").await;
    bind_user_to_role(&pool, user, role, Some(cluster_a), None, None).await;

    let on_a = AuthzRequest {
        cluster_id: cluster_a,
        namespace: None,
        resource: "pods",
        verb: "create",
    };
    let on_b = AuthzRequest {
        cluster_id: cluster_b,
        namespace: None,
        resource: "pods",
        verb: "create",
    };
    let p = principal_for(user);
    assert!(authorize(&pool, &p, &on_a).await.unwrap().allowed);
    assert!(!authorize(&pool, &p, &on_b).await.unwrap().allowed);
}

#[sqlx::test]
async fn custom_role_grants_specific_permission_only(pool: PgPool) {
    seed_builtin(&pool).await.unwrap();
    let user = seed_user(&pool, "dev").await;
    let cluster = Uuid::new_v4();
    let project = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    // Custom role: only get/list on pods.
    let role = seed_role(
        &pool,
        "pod-reader",
        RoleScopeLevel::Project,
        &[("pods", "get"), ("pods", "list")],
    )
    .await;
    bind_user_to_role(
        &pool,
        user,
        role,
        Some(cluster),
        Some(workspace),
        Some(project),
    )
    .await;

    let p = principal_for(user);
    let get_ok = AuthzRequest {
        cluster_id: cluster,
        namespace: Some("ns"),
        resource: "pods",
        verb: "get",
    };
    let delete_denied = AuthzRequest {
        cluster_id: cluster,
        namespace: Some("ns"),
        resource: "pods",
        verb: "delete",
    };
    assert!(authorize(&pool, &p, &get_ok).await.unwrap().allowed);
    assert!(!authorize(&pool, &p, &delete_denied).await.unwrap().allowed);
}

#[sqlx::test]
async fn group_binding_is_resolved(pool: PgPool) {
    seed_builtin(&pool).await.unwrap();
    let user = seed_user(&pool, "grouped-user").await;
    let group_id = Uuid::new_v4();
    sqlx::query("INSERT INTO groups (id, name) VALUES ($1, $2)")
        .bind(group_id)
        .bind("sre")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2)")
        .bind(user)
        .bind(group_id)
        .execute(&pool)
        .await
        .unwrap();
    // Bind a role to the group.
    let role = role_id_by_name(&pool, "platform-admin").await;
    sqlx::query("INSERT INTO role_bindings (id, role_id, group_id) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4())
        .bind(role)
        .bind(group_id)
        .execute(&pool)
        .await
        .unwrap();

    let groups = repository::list_user_groups(&pool, user).await.unwrap();
    assert_eq!(groups.len(), 1);
    let cluster = Uuid::new_v4();
    let req = AuthzRequest {
        cluster_id: cluster,
        namespace: None,
        resource: "nodes",
        verb: "get",
    };
    assert!(
        authorize(&pool, &principal_for(user), &req)
            .await
            .unwrap()
            .allowed
    );
}

async fn role_id_by_name(pool: &PgPool, name: &str) -> Uuid {
    let row: (Uuid,) = sqlx::query_as("SELECT id FROM roles WHERE name=$1")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap();
    row.0
}

#[test]
fn decision_helpers() {
    assert!(Decision::allow("x").allowed);
    assert!(!Decision::deny("y").allowed);
}
