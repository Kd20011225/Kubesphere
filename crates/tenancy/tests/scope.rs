//! Tenant-scope integration tests. These need BOTH the tenancy AND identity
//! migrations (scope reads role_bindings/groups from identity's tables). We
//! depend on identity as a dev-dependency and run both migration sets manually
//! inside a #[sqlx::test(migrations = false)] pool (so neither crate's set is
//! auto-applied; we control the order to keep the shared `_sqlx_migrations`
//! table contiguous).

use identity::domain::IdentitySource;
use platform_common::principal::{IdentitySource as PSource, Principal};
use sqlx::PgPool;
use tenancy::{domain::ClusterConnMode, repository, scope};
use uuid::Uuid;

/// Apply BOTH crates' migrations into the test DB in version order. The test
/// uses `migrations = false` so neither set is auto-applied; we control the
/// order so the shared `_sqlx_migrations` table is contiguous (identity's
/// 00001, then tenancy's 00002).
async fn apply_migrations(pool: &PgPool) {
    identity::migrate(pool).await.expect("identity migrations");
    tenancy::migrate(pool).await.expect("tenancy migrations");
}

async fn seed_hierarchy(pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
    let cluster = Uuid::new_v4();
    repository::insert_cluster(
        pool,
        cluster,
        "c",
        ClusterConnMode::DirectKubeconfig,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    let ws_a = Uuid::new_v4();
    let ws_b = Uuid::new_v4();
    repository::insert_workspace(pool, ws_a, "ws-a", cluster)
        .await
        .unwrap();
    repository::insert_workspace(pool, ws_b, "ws-b", cluster)
        .await
        .unwrap();
    let proj_a = Uuid::new_v4();
    let proj_b = Uuid::new_v4();
    repository::insert_project(pool, proj_a, "p-a", ws_a, cluster, "ns-a")
        .await
        .unwrap();
    repository::insert_project(pool, proj_b, "p-b", ws_b, cluster, "ns-b")
        .await
        .unwrap();
    (cluster, ws_a, proj_a, proj_b)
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

/// Bind a user to project A only (project-scoped role).
async fn bind_to_project_a(pool: &PgPool, user_id: Uuid, cluster: Uuid, ws_a: Uuid, proj_a: Uuid) {
    let role = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO roles (id, name, scope_level) VALUES ($1, 'project-reader', 'project')",
    )
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO role_bindings (id, role_id, user_id, cluster_id, workspace_id, project_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::new_v4())
    .bind(role)
    .bind(user_id)
    .bind(cluster)
    .bind(ws_a)
    .bind(proj_a)
    .execute(pool)
    .await
    .unwrap();
}

fn principal(user_id: Uuid) -> Principal {
    Principal {
        user_id,
        subject: format!("u-{user_id}"),
        display_name: "t".into(),
        email: None,
        source: PSource::Oidc,
        groups: vec![],
        tenant_scope: None,
        jti: None,
    }
}

#[sqlx::test(migrations = false)]
async fn cross_tenant_isolation(pool: PgPool) {
    apply_migrations(&pool).await;
    let (cluster, ws_a, proj_a, _proj_b) = seed_hierarchy(&pool).await;
    let user_a = seed_user(&pool, "user-a").await;
    bind_to_project_a(&pool, user_a, cluster, ws_a, proj_a).await;

    let p = principal(user_a);

    // user_a sees only ns-a, NOT ns-b.
    let visible = scope::visible_namespaces(&pool, &p, cluster).await.unwrap();
    let set = visible.expect("scoped principal returns a concrete set");
    assert!(
        set.contains(&"ns-a".to_string()),
        "should see ns-a: {set:?}"
    );
    assert!(
        !set.contains(&"ns-b".to_string()),
        "must NOT see cross-tenant ns-b: {set:?}"
    );

    // assert_visible allows ns-a, denies ns-b.
    let proj = scope::assert_visible(&pool, &p, cluster, "ns-a")
        .await
        .unwrap();
    assert_eq!(proj.id, proj_a);
    let err = scope::assert_visible(&pool, &p, cluster, "ns-b")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        platform_common::error::AppError::TenantScopeViolation(_)
    ));
}

#[sqlx::test(migrations = false)]
async fn platform_admin_sees_all(pool: PgPool) {
    apply_migrations(&pool).await;
    let (cluster, _ws, _pa, _pb) = seed_hierarchy(&pool).await;
    let admin = seed_user(&pool, "admin").await;
    // Grant a platform-scope binding (cluster_id NULL) => sees all clusters.
    let role = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO roles (id, name, scope_level) VALUES ($1, 'platform-admin', 'platform')",
    )
    .bind(role)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO role_bindings (id, role_id, user_id) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4())
        .bind(role)
        .bind(admin)
        .execute(&pool)
        .await
        .unwrap();
    let p = principal(admin);

    let visible = scope::visible_namespaces(&pool, &p, cluster).await.unwrap();
    assert!(
        visible.is_none(),
        "platform-admin sees all (None): {visible:?}"
    );
    // assert_visible resolves the project regardless of who owns it.
    scope::assert_visible(&pool, &p, cluster, "ns-a")
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn unmanaged_namespace_denied(pool: PgPool) {
    apply_migrations(&pool).await;
    let (cluster, ws_a, proj_a, _) = seed_hierarchy(&pool).await;
    let user_a = seed_user(&pool, "user-a").await;
    bind_to_project_a(&pool, user_a, cluster, ws_a, proj_a).await;
    let p = principal(user_a);

    // A namespace with no project at all is denied (not a managed tenant).
    let err = scope::assert_visible(&pool, &p, cluster, "kube-system")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        platform_common::error::AppError::TenantScopeViolation(_)
    ));
}
