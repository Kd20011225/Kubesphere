//! Unit tests for the Kubernetes error model — no cluster required.

use kubernetes::error;
use platform_common::error::AppError;

fn api_status(code: u16, message: &str) -> kube::Error {
    kube::Error::Api(Box::new(kube::core::Status {
        code,
        message: message.to_string(),
        reason: "test".to_string(),
        ..Default::default()
    }))
}

fn mapped(code: u16) -> (axum::http::StatusCode, &'static str) {
    let err = error::map(api_status(code, "boom"));
    (err.status(), err.code())
}

#[test]
fn api_status_codes_map_to_stable_envelope() {
    use axum::http::StatusCode;
    assert_eq!(mapped(400), (StatusCode::BAD_REQUEST, "K8S_INVALID"));
    assert_eq!(mapped(422), (StatusCode::BAD_REQUEST, "K8S_INVALID"));
    assert_eq!(mapped(403), (StatusCode::FORBIDDEN, "K8S_FORBIDDEN"));
    assert_eq!(mapped(404), (StatusCode::NOT_FOUND, "K8S_NOT_FOUND"));
    assert_eq!(mapped(409), (StatusCode::CONFLICT, "K8S_CONFLICT"));
    assert_eq!(
        mapped(429),
        (StatusCode::TOO_MANY_REQUESTS, "K8S_THROTTLED")
    );
    assert_eq!(mapped(500), (StatusCode::BAD_GATEWAY, "K8S_UPSTREAM_ERROR"));
    assert_eq!(mapped(503), (StatusCode::BAD_GATEWAY, "K8S_UPSTREAM_ERROR"));
}

#[test]
fn upstream_message_is_surfaced_for_client_errors() {
    let err = error::map(api_status(409, "the object has been modified"));
    assert!(matches!(err, AppError::KubeConflict(_)));
    assert!(err.to_string().contains("the object has been modified"));
}

#[test]
fn transient_only_for_429_and_5xx() {
    for code in [429u16, 500, 502, 503, 504] {
        assert!(error::is_transient(&api_status(code, "x")), "{code}");
    }
    for code in [400u16, 401, 403, 404, 409, 422] {
        assert!(!error::is_transient(&api_status(code, "x")), "{code}");
    }
}

#[tokio::test]
async fn missing_channel_maps_to_503_cluster_disconnected() {
    // CoreState without a kube channel: every endpoint must answer 503
    // CLUSTER_DISCONNECTED, never panic.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://postgres:postgres@127.0.0.1:1/unused")
        .expect("lazy pool");
    let state = platform_core::CoreState::new(pool, platform_core::metrics::install());
    let err = match error::client(&state) {
        Err(err) => err,
        Ok(_) => panic!("no client without channel"),
    };
    assert_eq!(err.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err.code(), "CLUSTER_DISCONNECTED");
}
