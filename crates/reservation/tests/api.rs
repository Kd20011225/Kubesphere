//! End-to-end API tests. Each `#[sqlx::test]` runs against a fresh, migrated
//! PostgreSQL database created from `DATABASE_URL`.
//!
//! Tests go through the *full* platform router (middleware stack included),
//! exactly as the root binary assembles it.

use std::{sync::Arc, time::Duration};

use axum::{Router, body::Body, http::Request, http::StatusCode};
use http_body_util::BodyExt;
use platform_core::{CoreState, MiddlewareConfig, build_router};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::sync::Barrier;
use tower::ServiceExt;
use utoipa::OpenApi;
use uuid::Uuid;

fn app(pool: PgPool) -> Router {
    let state = CoreState::new(pool.clone(), platform_core::metrics::install());
    let openapi = platform_core::openapi::build_openapi(vec![
        reservation::openapi::ReservationApiDoc::openapi(),
    ]);
    build_router(
        state,
        &MiddlewareConfig {
            request_timeout: Duration::from_secs(30),
            body_limit_bytes: 1_048_576,
            cors_allowed_origins: Vec::new(),
            rate_limit_per_second: 10_000,
            rate_limit_window: Duration::from_secs(1),
        },
        vec![reservation::routes(pool)],
        openapi,
    )
}

async fn request(app: Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(json) => {
            builder = builder.header("content-type", "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .oneshot(builder.body(payload).expect("request build"))
        .await
        .expect("router oneshot");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn post_json(app: Router, uri: &str, body: Value) -> (StatusCode, Value) {
    request(app, "POST", uri, Some(body)).await
}

async fn get(app: Router, uri: &str) -> (StatusCode, Value) {
    request(app, "GET", uri, None).await
}

/// Create a cluster through the API and return its id.
async fn create_cluster(pool: &PgPool, name: &str, total_cpu: i32) -> Uuid {
    let (status, body) = post_json(
        app(pool.clone()),
        "/api/v1/clusters",
        json!({ "name": name, "total_cpu": total_cpu }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "cluster creation failed: {body}"
    );
    Uuid::parse_str(body["id"].as_str().expect("cluster id")).expect("uuid")
}

async fn reserve(
    pool: &PgPool,
    request_id: &str,
    cluster_id: Uuid,
    cpu: i32,
) -> (StatusCode, Value) {
    post_json(
        app(pool.clone()),
        "/api/v1/reservations",
        json!({
            "request_id": request_id,
            "task_id": format!("task-{request_id}"),
            "cluster_id": cluster_id,
            "cpu": cpu,
        }),
    )
    .await
}

// 1. Creating a valid cluster succeeds.
#[sqlx::test]
async fn create_cluster_success(pool: PgPool) {
    let (status, body) = post_json(
        app(pool),
        "/api/v1/clusters",
        json!({ "name": "cluster-a", "total_cpu": 32 }),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["name"], "cluster-a");
    assert_eq!(body["total_cpu"], 32);
    assert_eq!(body["reserved_cpu"], 0);
    assert_eq!(body["available_cpu"], 32);
    assert_eq!(body["enabled"], true);
    assert_eq!(body["healthy"], true);
    assert_eq!(body["draining"], false);
}

// 2. total_cpu <= 0 is rejected; empty name is rejected; duplicate name conflicts.
#[sqlx::test]
async fn create_cluster_validation(pool: PgPool) {
    let (status, body) = post_json(
        app(pool.clone()),
        "/api/v1/clusters",
        json!({ "name": "bad", "total_cpu": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "VALIDATION_ERROR");

    let (status, _) = post_json(
        app(pool.clone()),
        "/api/v1/clusters",
        json!({ "name": "neg", "total_cpu": -4 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = post_json(
        app(pool.clone()),
        "/api/v1/clusters",
        json!({ "name": "  ", "total_cpu": 4 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    create_cluster(&pool, "dup", 4).await;
    let (status, body) = post_json(
        app(pool),
        "/api/v1/clusters",
        json!({ "name": "dup", "total_cpu": 4 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "DUPLICATE_CLUSTER_NAME");
}

// 3. Reserving more CPU than available fails with 409 INSUFFICIENT_RESOURCE.
#[sqlx::test]
async fn reservation_fails_when_cpu_insufficient(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "small", 4).await;

    let (status, body) = reserve(&pool, "req-too-big", cluster_id, 5).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "INSUFFICIENT_RESOURCE");
    assert_eq!(body["request_id"], "req-too-big");

    // Failed reservation must not have deducted anything.
    let (_, cluster) = get(app(pool.clone()), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(cluster["reserved_cpu"], 0);
    assert_eq!(cluster["available_cpu"], 4);

    // Unknown cluster -> 404.
    let (status, body) = reserve(&pool, "req-ghost", Uuid::new_v4(), 1).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "CLUSTER_NOT_FOUND");

    // cpu <= 0 -> 400.
    let (status, _) = reserve(&pool, "req-zero", cluster_id, 0).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// 4. Repeating the same request_id returns the original reservation and does
//    not deduct CPU twice.
#[sqlx::test]
async fn duplicate_request_id_is_idempotent(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "idem", 8).await;

    let (status, first) = reserve(&pool, "req-001", cluster_id, 3).await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, second) = reserve(&pool, "req-001", cluster_id, 3).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(first["id"], second["id"]);
    assert_eq!(second["request_id"], "req-001");

    let (_, cluster) = get(app(pool), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(
        cluster["reserved_cpu"], 3,
        "CPU must be deducted exactly once"
    );
    assert_eq!(cluster["available_cpu"], 5);
}

// 5. Releasing twice is idempotent: CPU is returned exactly once.
#[sqlx::test]
async fn duplicate_release_is_idempotent(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "rel", 4).await;
    let (_, reservation) = reserve(&pool, "req-rel", cluster_id, 2).await;
    let reservation_id = reservation["id"].as_str().expect("reservation id");
    let uri = format!("/api/v1/reservations/{reservation_id}/release");

    let (status, released) = post_json(app(pool.clone()), &uri, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(released["status"], "released");
    assert!(released["released_at"].is_string());

    let (status, replayed) = post_json(app(pool.clone()), &uri, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed["status"], "released");
    assert_eq!(replayed["id"], released["id"]);

    let (_, cluster) = get(app(pool.clone()), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(
        cluster["reserved_cpu"], 0,
        "CPU must be returned exactly once"
    );

    // Releasing a non-existent reservation -> 404.
    let (status, body) = post_json(
        app(pool),
        &format!("/api/v1/reservations/{}/release", Uuid::new_v4()),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "RESERVATION_NOT_FOUND");
}

// 6. 24 concurrent requests race for 10 CPUs: exactly 10 win, nothing oversold.
#[sqlx::test]
async fn concurrent_reservations_never_oversell(pool: PgPool) {
    // The sqlx::test pool is small; build a larger one on the same test
    // database so the race is genuinely parallel.
    let big_pool = PgPoolOptions::new()
        .max_connections(30)
        .connect_with((*pool.connect_options()).clone())
        .await
        .expect("big pool");

    let cluster_id = create_cluster(&big_pool, "race", 10).await;

    const REQUESTS: usize = 24;
    let barrier = Arc::new(Barrier::new(REQUESTS));
    let mut handles = Vec::new();
    for i in 0..REQUESTS {
        let pool = big_pool.clone();
        let barrier = barrier.clone();
        handles.push(tokio::spawn(async move {
            barrier.wait().await; // maximize simultaneity
            reserve(&pool, &format!("req-race-{i}"), cluster_id, 1)
                .await
                .0
        }));
    }

    let mut created = 0;
    let mut conflicted = 0;
    for handle in handles {
        match handle.await.expect("join") {
            StatusCode::CREATED => created += 1,
            StatusCode::CONFLICT => conflicted += 1,
            other => panic!("unexpected status {other}"),
        }
    }
    assert_eq!(created, 10, "exactly total_cpu reservations may succeed");
    assert_eq!(conflicted, REQUESTS - 10);

    let (_, cluster) = get(app(big_pool), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(cluster["reserved_cpu"], 10);
    assert_eq!(cluster["available_cpu"], 0);
}

// 7. Unhealthy, draining, or disabled clusters reject reservations with 409.
#[sqlx::test]
async fn unavailable_cluster_rejects_reservations(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "flaky", 8).await;

    for (i, column) in ["healthy", "draining", "enabled"].iter().enumerate() {
        let value = match *column {
            "healthy" | "enabled" => "FALSE",
            _ => "TRUE", // draining = true rejects
        };
        sqlx::query(&format!(
            "UPDATE clusters SET {column} = {value} WHERE id = $1"
        ))
        .bind(cluster_id)
        .execute(&pool)
        .await
        .expect("update cluster");

        let (status, body) = reserve(&pool, &format!("req-unavail-{i}"), cluster_id, 1).await;
        assert_eq!(status, StatusCode::CONFLICT, "{column} must reject");
        assert_eq!(body["code"], "CLUSTER_UNAVAILABLE");

        // Restore.
        let restore = match *column {
            "healthy" | "enabled" => "TRUE",
            _ => "FALSE",
        };
        sqlx::query(&format!(
            "UPDATE clusters SET {column} = {restore} WHERE id = $1"
        ))
        .bind(cluster_id)
        .execute(&pool)
        .await
        .expect("restore cluster");
    }

    // Healthy again: reservation succeeds.
    let (status, _) = reserve(&pool, "req-final", cluster_id, 1).await;
    assert_eq!(status, StatusCode::CREATED);
}

// GET /clusters/:id exposes the computed availability view; unknown id -> 404.
#[sqlx::test]
async fn get_cluster_reports_availability(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "view", 16).await;
    reserve(&pool, "req-view", cluster_id, 6).await;

    let (status, cluster) = get(app(pool.clone()), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cluster["total_cpu"], 16);
    assert_eq!(cluster["reserved_cpu"], 6);
    assert_eq!(cluster["available_cpu"], 10);
    assert_eq!(cluster["enabled"], true);
    assert_eq!(cluster["healthy"], true);
    assert_eq!(cluster["draining"], false);

    let (status, body) = get(app(pool), &format!("/api/v1/clusters/{}", Uuid::new_v4())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "CLUSTER_NOT_FOUND");
}

// 8. Reusing an idempotency key with a DIFFERENT payload conflicts (ADR 0004).
#[sqlx::test]
async fn idempotency_key_reuse_with_different_payload_conflicts(pool: PgPool) {
    let cluster_id = create_cluster(&pool, "idem-conflict", 8).await;

    let (status, first) = reserve(&pool, "req-same-key", cluster_id, 3).await;
    assert_eq!(status, StatusCode::CREATED);

    // Same key, different cpu -> 409 IDEMPOTENCY_CONFLICT.
    let (status, body) = post_json(
        app(pool.clone()),
        "/api/v1/reservations",
        json!({
            "request_id": "req-same-key",
            "task_id": "task-req-same-key",
            "cluster_id": cluster_id,
            "cpu": 5,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "IDEMPOTENCY_CONFLICT");
    assert_eq!(body["request_id"], "req-same-key");

    // Same key, different task_id -> 409 as well.
    let (status, _) = post_json(
        app(pool.clone()),
        "/api/v1/reservations",
        json!({
            "request_id": "req-same-key",
            "task_id": "another-task",
            "cluster_id": cluster_id,
            "cpu": 3,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The conflict must not have touched the original reservation or balance.
    let (_, cluster) = get(app(pool.clone()), &format!("/api/v1/clusters/{cluster_id}")).await;
    assert_eq!(cluster["reserved_cpu"], 3);

    // The identical payload still replays fine afterwards.
    let (status, replayed) = reserve(&pool, "req-same-key", cluster_id, 3).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replayed["id"], first["id"]);
}

// Legacy (unversioned) routes keep working during the migration window and
// carry a Deprecation header.
#[sqlx::test]
async fn legacy_routes_remain_compatible(pool: PgPool) {
    let response = app(pool)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/clusters")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"legacy","total_cpu":4}"#))
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(
        response
            .headers()
            .get("deprecation")
            .expect("deprecation header"),
        "true"
    );
}
