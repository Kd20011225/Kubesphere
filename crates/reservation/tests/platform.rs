//! Platform-core behavior tests: probes, metrics, and the security
//! middleware stack (request id, body limit, timeout, CORS, rate limit),
//! exercised through the same router assembly the binary uses.

use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
    routing::get,
};
use http_body_util::BodyExt;
use platform_core::{CoreState, MiddlewareConfig, build_router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use utoipa::OpenApi;
use uuid::Uuid;

fn mw() -> MiddlewareConfig {
    MiddlewareConfig {
        request_timeout: Duration::from_secs(30),
        body_limit_bytes: 1_048_576,
        cors_allowed_origins: Vec::new(),
        rate_limit_per_second: 10_000,
        rate_limit_window: Duration::from_secs(1),
    }
}

fn app_with(pool: PgPool, mw: &MiddlewareConfig, extra: Vec<Router<CoreState>>) -> Router {
    let state = CoreState::new(pool.clone(), platform_core::metrics::install());
    let openapi = platform_core::openapi::build_openapi(vec![
        reservation::openapi::ReservationApiDoc::openapi(),
    ]);
    let mut extensions = vec![reservation::routes(pool)];
    extensions.extend(extra);
    build_router(state, mw, extensions, openapi)
}

fn app(pool: PgPool) -> Router {
    app_with(pool, &mw(), Vec::new())
}

async fn response_parts(
    resp: axum::response::Response,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    (
        status,
        headers,
        String::from_utf8(bytes.to_vec()).expect("utf8 body"),
    )
}

async fn call(
    app: Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(json) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .oneshot(builder.body(payload).expect("request build"))
        .await
        .expect("router oneshot");
    response_parts(resp).await
}

// --- probes ---------------------------------------------------------------

#[sqlx::test]
async fn livez_and_readyz_report_health(pool: PgPool) {
    let app = app(pool);

    let (status, _, body) = call(app.clone(), "GET", "/livez", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");

    // Readiness performs a real SELECT 1 against the live test database.
    let (status, _, body) = call(app, "GET", "/readyz", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");
}

#[sqlx::test]
async fn readyz_fails_when_database_is_down(pool: PgPool) {
    let app = app(pool.clone());
    // Simulate dependency failure by closing the pool behind the router.
    pool.close().await;

    let (status, _, body) = call(app, "GET", "/readyz", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        body.contains("database"),
        "body should name the dependency: {body}"
    );
}

// --- metrics ---------------------------------------------------------------

#[sqlx::test]
async fn metrics_expose_http_and_pool_series(pool: PgPool) {
    platform_core::metrics::spawn_pool_metrics(pool.clone(), Duration::from_millis(10));
    let app = app(pool);

    // Generate some HTTP traffic first so the series exist.
    let (status, _, _) = call(
        app.clone(),
        "GET",
        "/api/v1/clusters/00000000-0000-0000-0000-000000000000",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = call(app.clone(), "GET", "/livez", None).await;

    // Give the pool-gauge loop a tick.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (status, headers, body) = call(app, "GET", "/metrics", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .expect("content-type")
            .starts_with("text/plain"),
        "prometheus text format expected"
    );
    assert!(
        body.contains("platform_http_requests_total"),
        "http counter series missing:\n{body}"
    );
    assert!(
        body.contains("platform_http_request_duration_seconds"),
        "http histogram series missing"
    );
    assert!(
        body.contains("platform_db_pool_connections"),
        "db pool gauge missing"
    );
    // Route templating keeps cardinality bounded: concrete ids must not leak.
    assert!(
        !body.contains("00000000-0000-0000-0000-000000000000"),
        "uuid must be templated away"
    );
    assert!(
        body.contains("/api/v1/clusters/{id}"),
        "templated route expected"
    );
}

// --- request id --------------------------------------------------------------

#[sqlx::test]
async fn request_id_is_propagated_or_generated(pool: PgPool) {
    let app = app(pool);

    // Client-supplied id is echoed on the response.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/livez")
                .header("x-request-id", "client-req-123")
                .body(Body::empty())
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    assert_eq!(
        resp.headers().get("x-request-id").expect("x-request-id"),
        "client-req-123"
    );

    // Absent id -> server generates a UUID.
    let (_, headers, _) = call(app.clone(), "GET", "/livez", None).await;
    let generated = headers
        .get("x-request-id")
        .expect("generated x-request-id")
        .to_str()
        .expect("header value");
    Uuid::parse_str(generated).expect("generated id must be a uuid");

    // Hostile id (header-injection attempt shape) is replaced, never echoed.
    let resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/livez")
                .header("x-request-id", "x".repeat(500))
                .body(Body::empty())
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    let value = resp
        .headers()
        .get("x-request-id")
        .expect("x-request-id")
        .to_str()
        .expect("header value");
    Uuid::parse_str(value).expect("hostile id must be replaced by a uuid");
}

// --- body limit ---------------------------------------------------------------

#[sqlx::test]
async fn oversized_body_is_rejected_with_413(pool: PgPool) {
    let mw = MiddlewareConfig {
        body_limit_bytes: 64,
        ..mw()
    };
    let app = app_with(pool, &mw, Vec::new());

    let big_name = "n".repeat(200);
    let (status, _, body) = call(
        app,
        "POST",
        "/api/v1/clusters",
        Some(json!({ "name": big_name, "total_cpu": 4 })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(
        body.contains("PAYLOAD_TOO_LARGE"),
        "envelope expected: {body}"
    );
}

// --- timeout -------------------------------------------------------------------

#[sqlx::test]
async fn slow_requests_time_out_with_envelope(pool: PgPool) {
    // A test-only slow extension behind the same secured router.
    let slow: Router<CoreState> = Router::new().route(
        "/slow",
        get(|| async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            "done"
        }),
    );

    let mw = MiddlewareConfig {
        request_timeout: Duration::from_millis(50),
        ..mw()
    };
    let app = app_with(pool, &mw, vec![slow]);

    let (status, _, body) = call(app, "GET", "/api/v1/slow", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let json: Value = serde_json::from_str(&body).expect("error envelope json");
    assert_eq!(json["code"], "TIMEOUT");
}

// --- CORS -----------------------------------------------------------------------

#[sqlx::test]
async fn cors_whitelist_is_enforced(pool: PgPool) {
    let mw = MiddlewareConfig {
        cors_allowed_origins: vec!["https://console.example".to_string()],
        ..mw()
    };
    let app = app_with(pool, &mw, Vec::new());

    // Allowed origin: preflight succeeds and echoes the origin.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/api/v1/clusters")
                .header(header::ORIGIN, "https://console.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .body(Body::empty())
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .expect("allow-origin header"),
        "https://console.example"
    );

    // Disallowed origin: no allow-origin header is emitted.
    let resp = app
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/api/v1/clusters")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .body(Body::empty())
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    assert!(
        resp.headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "disallowed origin must not be reflected"
    );
}

// --- rate limit -------------------------------------------------------------------

#[sqlx::test]
async fn rate_limit_returns_429_envelope(pool: PgPool) {
    // A 60s window keeps the test wall-clock independent: with the default
    // 1s window, four sequential DB-backed requests can straddle the window
    // boundary on a slow CI runner and the over-budget request would land in
    // a fresh window (201 instead of 429).
    let mw = MiddlewareConfig {
        rate_limit_per_second: 3,
        rate_limit_window: Duration::from_secs(60),
        ..mw()
    };
    let app = app_with(pool, &mw, Vec::new());

    // All test requests share the fallback "unknown" bucket (no ConnectInfo).
    for i in 0..3 {
        let (status, _, _) = call(
            app.clone(),
            "POST",
            "/api/v1/clusters",
            Some(json!({ "name": format!("rl-{i}"), "total_cpu": 1 })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "request {i} within budget");
    }
    let (status, _, body) = call(
        app,
        "POST",
        "/api/v1/clusters",
        Some(json!({ "name": "rl-over", "total_cpu": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let json: Value = serde_json::from_str(&body).expect("error envelope json");
    assert_eq!(json["code"], "RATE_LIMITED");
}

// --- OpenAPI ------------------------------------------------------------------------

#[sqlx::test]
async fn openapi_document_is_served_and_complete(pool: PgPool) {
    let app = app(pool);
    let (status, _, body) = call(app, "GET", "/api-docs/openapi.json", None).await;
    assert_eq!(status, StatusCode::OK);
    let spec: Value = serde_json::from_str(&body).expect("openapi json");

    for path in [
        "/api/v1/clusters",
        "/api/v1/clusters/{id}",
        "/api/v1/reservations",
        "/api/v1/reservations/{id}/release",
    ] {
        assert!(spec["paths"][path].is_object(), "missing path {path}");
    }
    assert!(
        body.contains("IDEMPOTENCY_CONFLICT"),
        "idempotency semantics must be documented"
    );
    assert_eq!(spec["info"]["title"], "K3s Platform API");
}
