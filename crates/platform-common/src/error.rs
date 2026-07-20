//! Unified error type shared by platform-core and every extension.
//!
//! Every error is converted to the same JSON envelope:
//! `{ "code": "...", "message": "...", "request_id": <optional> }`.
//! Handlers never hand-write HTTP error responses; they return `AppError`
//! (or a type that converts into it) and let `IntoResponse` do the rest.

use axum::{Json, http::StatusCode, response::IntoResponse};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Validation(String),

    #[error("cluster not found")]
    ClusterNotFound,

    #[error("reservation not found")]
    ReservationNotFound,

    #[error("cluster name already exists")]
    DuplicateClusterName,

    #[error("cluster is not available for reservations")]
    ClusterUnavailable { request_id: String },

    #[error("cluster does not have enough available CPU")]
    InsufficientResource { request_id: String },

    /// Same idempotency key replayed with a *different* request payload.
    #[error("idempotency key was already used with a different request payload")]
    IdempotencyConflict { request_id: String },

    #[error("too many requests, slow down")]
    RateLimited,

    #[error("request body too large")]
    PayloadTooLarge,

    #[error("request timed out")]
    Timeout,

    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Validation(_) => StatusCode::BAD_REQUEST,
            Self::ClusterNotFound | Self::ReservationNotFound => StatusCode::NOT_FOUND,
            Self::DuplicateClusterName
            | Self::ClusterUnavailable { .. }
            | Self::InsufficientResource { .. }
            | Self::IdempotencyConflict { .. } => StatusCode::CONFLICT,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Timeout => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "VALIDATION_ERROR",
            Self::ClusterNotFound => "CLUSTER_NOT_FOUND",
            Self::ReservationNotFound => "RESERVATION_NOT_FOUND",
            Self::DuplicateClusterName => "DUPLICATE_CLUSTER_NAME",
            Self::ClusterUnavailable { .. } => "CLUSTER_UNAVAILABLE",
            Self::InsufficientResource { .. } => "INSUFFICIENT_RESOURCE",
            Self::IdempotencyConflict { .. } => "IDEMPOTENCY_CONFLICT",
            Self::RateLimited => "RATE_LIMITED",
            Self::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            Self::Timeout => "TIMEOUT",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    fn request_id(&self) -> Option<String> {
        match self {
            Self::ClusterUnavailable { request_id }
            | Self::InsufficientResource { request_id }
            | Self::IdempotencyConflict { request_id } => Some(request_id.clone()),
            _ => None,
        }
    }
}

/// The single error envelope returned by every endpoint.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Machine-readable error code, e.g. `INSUFFICIENT_RESOURCE`.
    pub code: &'static str,
    /// Human-readable description (never contains internal details).
    pub message: String,
    /// Echo of the idempotency key when the error concerns a specific request.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub request_id: Option<String>,
}

impl IntoResponse for AppError {
    fn into_response(self) -> axum::response::Response {
        let status = self.status();
        // Never leak internal details to clients; log them instead.
        let message = match &self {
            Self::Internal(detail) => {
                tracing::error!(error = %detail, "internal error");
                "internal server error".to_string()
            }
            other => other.to_string(),
        };
        let body = ErrorBody {
            code: self.code(),
            message,
            request_id: self.request_id(),
        };
        (status, Json(body)).into_response()
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        tracing::error!(error = %err, "database error");
        Self::Internal("database error".to_string())
    }
}

/// True when `err` is a PostgreSQL unique-constraint violation (SQLSTATE 23505).
pub fn is_unique_violation(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23505")
    )
}

/// True when `err` is a PostgreSQL foreign-key violation (SQLSTATE 23503).
pub fn is_foreign_key_violation(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23503")
    )
}
