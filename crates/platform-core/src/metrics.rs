//! Prometheus metrics via the `metrics` facade and the official
//! `metrics-exporter-prometheus` encoder (no hand-rolled exposition format).
//!
//! - HTTP: request counter + latency histogram labelled by method, route
//!   template and status code (cardinality bounded — see [`route_label`]).
//! - Database: connection-pool gauges refreshed by a background task.

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};
use metrics::{counter, describe_counter, describe_gauge, describe_histogram, gauge, histogram};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use sqlx::PgPool;
use uuid::Uuid;

use crate::state::CoreState;

pub const HTTP_REQUESTS_TOTAL: &str = "platform_http_requests_total";
pub const HTTP_REQUEST_DURATION: &str = "platform_http_request_duration_seconds";
pub const DB_POOL_CONNECTIONS: &str = "platform_db_pool_connections";
pub const DB_POOL_IDLE: &str = "platform_db_pool_idle_connections";

/// Install the global Prometheus recorder, returning the handle used by
/// `/metrics`. Idempotent (the recorder is a process-wide singleton) so both
/// `main` and any number of in-process tests may call it.
pub fn install() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let handle = PrometheusBuilder::new()
                .install_recorder()
                .expect("prometheus recorder must install exactly once");

            describe_counter!(
                HTTP_REQUESTS_TOTAL,
                "HTTP requests by method, route template and status code"
            );
            describe_histogram!(
                HTTP_REQUEST_DURATION,
                "HTTP request latency in seconds by method, route template and status code"
            );
            describe_gauge!(
                DB_POOL_CONNECTIONS,
                "Current number of open connections in the PostgreSQL pool"
            );
            describe_gauge!(DB_POOL_IDLE, "Current number of idle pooled connections");

            handle
        })
        .clone()
}

/// Keep path cardinality bounded: UUID segments collapse to `{id}` and any
/// path outside the known route set collapses to `unmatched`.
pub fn route_label(path: &str) -> String {
    let templated = path
        .split('/')
        .map(|seg| {
            if Uuid::parse_str(seg).is_ok() {
                "{id}"
            } else {
                seg
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    match templated.as_str() {
        "/api/v1/clusters"
        | "/api/v1/clusters/{id}"
        | "/api/v1/reservations"
        | "/api/v1/reservations/{id}/release"
        // legacy, unversioned aliases
        | "/clusters"
        | "/clusters/{id}"
        | "/reservations"
        | "/reservations/{id}/release"
        | "/livez"
        | "/readyz"
        | "/metrics"
        | "/api-docs/openapi.json" => templated,
        _ => "unmatched".to_string(),
    }
}

/// Records request count + latency for every request, including errors and
/// rate-limited ones (the middleware wraps the whole router).
pub async fn track_http_metrics(req: axum::extract::Request, next: Next) -> Response {
    let method = req.method().as_str().to_string();
    let path = route_label(req.uri().path());
    let start = Instant::now();

    let resp = next.run(req).await;

    let status = resp.status().as_u16().to_string();
    let labels = [("method", method), ("path", path), ("status", status)];
    counter!(HTTP_REQUESTS_TOTAL, &labels).increment(1);
    histogram!(HTTP_REQUEST_DURATION, &labels).record(start.elapsed().as_secs_f64());
    resp
}

/// Periodically refresh database pool gauges until the runtime shuts down.
pub fn spawn_pool_metrics(pool: PgPool, interval: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        loop {
            ticker.tick().await;
            gauge!(DB_POOL_CONNECTIONS).set(f64::from(pool.size()));
            gauge!(DB_POOL_IDLE).set(pool.num_idle() as f64);
        }
    })
}

/// `GET /metrics`: Prometheus text exposition format.
pub async fn metrics_handler(State(state): State<CoreState>) -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        state.metrics.render(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_label_templates_uuid_segments() {
        let id = Uuid::new_v4();
        assert_eq!(
            route_label(&format!("/api/v1/clusters/{id}")),
            "/api/v1/clusters/{id}"
        );
        assert_eq!(
            route_label(&format!("/reservations/{id}/release")),
            "/reservations/{id}/release"
        );
    }

    #[test]
    fn route_label_bounds_cardinality() {
        assert_eq!(route_label("/api/v1/clusters"), "/api/v1/clusters");
        assert_eq!(route_label("/random/garbage"), "unmatched");
        assert_eq!(route_label("/api/v1/clusters/not-a-uuid"), "unmatched");
    }
}
