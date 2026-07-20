//! Liveness and readiness probes.
//!
//! - `/livez`: the process is up and its event loop responds. No dependency
//!   checks — a failing dependency must never restart the pod.
//! - `/readyz`: every required dependency is verified for real (currently a
//!   round-trip `SELECT 1` against PostgreSQL); failure removes the pod from
//!   Service endpoints.

use axum::{extract::State, http::StatusCode, response::IntoResponse};
use tracing::warn;

use crate::state::CoreState;

/// Liveness: always OK once the router is serving.
pub async fn livez() -> &'static str {
    "ok"
}

/// Readiness: verifies the database dependency with a real round-trip.
pub async fn readyz(State(state): State<CoreState>) -> impl IntoResponse {
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => (StatusCode::OK, "ok").into_response(),
        Err(err) => {
            warn!(error = %err, "readiness check failed: database unreachable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "not ready: database unreachable",
            )
                .into_response()
        }
    }
}
