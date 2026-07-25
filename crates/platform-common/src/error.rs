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

    // --- Kubernetes API error model (M1) -----------------------------------
    // The platform speaks to the API server on behalf of the UI; Kubernetes
    // `Status` responses are mapped onto this stable set (see ADR 0003 —
    // writes go straight to the API server, so its errors are authoritative).
    /// No kubeconfig / in-cluster config, or the API server is unreachable.
    #[error("kubernetes cluster is not reachable: {0}")]
    ClusterDisconnected(String),

    /// API server answered 403 (RBAC denial).
    #[error("forbidden by kubernetes RBAC: {0}")]
    KubeForbidden(String),

    /// API server answered 404.
    #[error("kubernetes resource not found: {0}")]
    KubeNotFound(String),

    /// API server answered 409 (optimistic-concurrency conflict, already
    /// exists, ...). Clients should re-read and retry their change.
    #[error("kubernetes conflict: {0}")]
    KubeConflict(String),

    /// API server answered 400/422 (validation).
    #[error("invalid kubernetes object: {0}")]
    KubeInvalid(String),

    /// API server answered 429 (its own rate limiting / priority&fairness).
    #[error("kubernetes API server is throttling requests: {0}")]
    KubeThrottled(String),

    /// API server answered 5xx or the transport failed mid-request.
    #[error("kubernetes API server error: {0}")]
    KubeUpstream(String),

    /// This platform instance runs with cluster writes disabled
    /// (`KUBE_WRITES_ENABLED` unset/false) — the safe default while there is
    /// no end-user authentication (ADR 0005).
    #[error(
        "kubernetes write operations are disabled on this platform instance (set KUBE_WRITES_ENABLED=true to allow them)"
    )]
    KubeWritesDisabled,

    // --- M2 identity & authorization (ADR 0005) ---------------------------
    /// No valid credential presented, or the session was revoked.
    #[error("authentication required: {0}")]
    Unauthorized(String),

    /// Authenticated, but the principal lacks permission for this action.
    #[error("forbidden: {0}")]
    Forbidden(String),

    /// The action targets a tenant the principal has no scope over
    /// (cross-workspace / cross-project access).
    #[error("tenant scope violation: {0}")]
    TenantScopeViolation(String),

    /// The requested cluster id is not registered with the platform.
    #[error("cluster not registered: {0}")]
    ClusterNotRegistered(String),

    /// Per-user impersonation was requested but is disabled on this instance.
    #[error("impersonation is disabled (set KUBE_IMPERSONATION_ENABLED=true to enable)")]
    ImpersonationDisabled,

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
            Self::RateLimited | Self::KubeThrottled(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::ClusterDisconnected(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::KubeForbidden(_) => StatusCode::FORBIDDEN,
            Self::KubeNotFound(_) => StatusCode::NOT_FOUND,
            Self::KubeConflict(_) => StatusCode::CONFLICT,
            Self::KubeInvalid(_) => StatusCode::BAD_REQUEST,
            Self::KubeUpstream(_) => StatusCode::BAD_GATEWAY,
            Self::KubeWritesDisabled => StatusCode::FORBIDDEN,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::TenantScopeViolation(_) => StatusCode::FORBIDDEN,
            Self::ClusterNotRegistered(_) => StatusCode::NOT_FOUND,
            Self::ImpersonationDisabled => StatusCode::FORBIDDEN,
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
            Self::ClusterDisconnected(_) => "CLUSTER_DISCONNECTED",
            Self::KubeForbidden(_) => "K8S_FORBIDDEN",
            Self::KubeNotFound(_) => "K8S_NOT_FOUND",
            Self::KubeConflict(_) => "K8S_CONFLICT",
            Self::KubeInvalid(_) => "K8S_INVALID",
            Self::KubeThrottled(_) => "K8S_THROTTLED",
            Self::KubeUpstream(_) => "K8S_UPSTREAM_ERROR",
            Self::KubeWritesDisabled => "KUBE_WRITES_DISABLED",
            Self::Unauthorized(_) => "UNAUTHORIZED",
            Self::Forbidden(_) => "FORBIDDEN",
            Self::TenantScopeViolation(_) => "TENANT_SCOPE_VIOLATION",
            Self::ClusterNotRegistered(_) => "CLUSTER_NOT_REGISTERED",
            Self::ImpersonationDisabled => "IMPERSONATION_DISABLED",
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

    /// Prepend context (e.g. which YAML document failed) to the message while
    /// preserving the variant — status code and error code stay stable.
    pub fn annotate(self, context: &str) -> Self {
        let wrap = |msg: String| format!("{context}: {msg}");
        match self {
            Self::Validation(m) => Self::Validation(wrap(m)),
            Self::ClusterDisconnected(m) => Self::ClusterDisconnected(wrap(m)),
            Self::KubeForbidden(m) => Self::KubeForbidden(wrap(m)),
            Self::KubeNotFound(m) => Self::KubeNotFound(wrap(m)),
            Self::KubeConflict(m) => Self::KubeConflict(wrap(m)),
            Self::KubeInvalid(m) => Self::KubeInvalid(wrap(m)),
            Self::KubeThrottled(m) => Self::KubeThrottled(wrap(m)),
            Self::KubeUpstream(m) => Self::KubeUpstream(wrap(m)),
            other => other,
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
