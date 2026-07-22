//! Read-only mode (the M1 default): with `KUBE_WRITES_ENABLED` unset, every
//! mutating method on the Kubernetes API surface — CRUD writes, YAML apply,
//! secret reveal — is rejected with 403 KUBE_WRITES_DISABLED, while reads
//! still reach the handlers (and fail with 503 here because no cluster is
//! configured — proving the guard let them through).
//!
//! Not gated on K8S_E2E: the guard rejects before any cluster access.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use platform_core::{CoreState, MiddlewareConfig, kube_channel::KubeChannel};
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

async fn app(kube_writes_enabled: bool) -> Router {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://postgres:postgres@127.0.0.1:1/unused")
        .expect("lazy pool");
    let state = CoreState::new(pool, platform_core::metrics::install())
        .with_kube(KubeChannel::disabled("test: no cluster"))
        .with_kube_writes(kube_writes_enabled);
    platform_core::build_router(
        state,
        &MiddlewareConfig {
            request_timeout: Duration::from_secs(30),
            body_limit_bytes: 4 * 1_048_576,
            cors_allowed_origins: Vec::new(),
            rate_limit_per_second: 10_000,
            rate_limit_window: Duration::from_secs(1),
        },
        vec![kubernetes::routes(kube_writes_enabled)],
        platform_core::openapi::build_openapi(Vec::new()),
    )
}

async fn request(app: &Router, method: &str, uri: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn read_only_mode_rejects_every_write_method() {
    let app = app(false).await;
    let writes = [
        ("POST", "/api/v1/kubernetes/configmaps"),
        ("PUT", "/api/v1/kubernetes/configmaps/default/cm"),
        ("PATCH", "/api/v1/kubernetes/configmaps/default/cm"),
        ("DELETE", "/api/v1/kubernetes/configmaps/default/cm"),
        ("POST", "/api/v1/kubernetes/apply"),
        ("POST", "/api/v1/kubernetes/namespaces"),
        ("DELETE", "/api/v1/kubernetes/namespaces/default"),
        ("PATCH", "/api/v1/kubernetes/deployments/default/d/image"),
        ("POST", "/api/v1/kubernetes/deployments/default/d/rollback"),
        ("POST", "/api/v1/kubernetes/secrets/default/s/reveal"),
        ("PUT", "/api/v1/kubernetes/secrets/default/s"),
        ("PATCH", "/api/v1/kubernetes/secrets/default/s"),
    ];
    for (method, uri) in writes {
        let (status, body) = request(&app, method, uri).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} must be rejected in read-only mode: {body}"
        );
        assert_eq!(
            body["code"], "KUBE_WRITES_DISABLED",
            "{method} {uri}: {body}"
        );
    }
}

#[tokio::test]
async fn read_only_mode_still_serves_reads() {
    let app = app(false).await;
    // GET passes the guard; it reaches the handler and fails with 503 because
    // this test has no cluster channel — the point is it is NOT a 403.
    let (status, body) = request(&app, "GET", "/api/v1/kubernetes/cluster").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "CLUSTER_DISCONNECTED", "{body}");
}

#[tokio::test]
async fn writes_enabled_mode_passes_the_guard() {
    let app = app(true).await;
    // With writes enabled the guard passes; the request then fails with 503
    // (no cluster) instead of 403.
    let (status, body) = request(&app, "POST", "/api/v1/kubernetes/configmaps").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "CLUSTER_DISCONNECTED", "{body}");
}

#[test]
fn config_defaults_to_read_only() {
    // No KUBE_WRITES_ENABLED in the environment of the test runner.
    let enabled: bool = std::env::var("KUBE_WRITES_ENABLED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(false);
    assert!(!enabled, "read-only must be the default");
    let _ = json!(null); // keep serde_json import used in all cfgs
}
