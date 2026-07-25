//! Mapping of `kube` errors onto the platform error envelope.
//!
//! The API server's `Status` body is authoritative (ADR 0003 — writes go
//! straight to the API server), so its machine-readable `reason`/`message`
//! and HTTP code drive the mapping:
//!
//! | API server              | HTTP | envelope code        |
//! |-------------------------|------|----------------------|
//! | 400 / 422               | 400  | K8S_INVALID          |
//! | 403                     | 403  | K8S_FORBIDDEN        |
//! | 404                     | 404  | K8S_NOT_FOUND        |
//! | 409 (incl. stale RV)    | 409  | K8S_CONFLICT         |
//! | 429                     | 429  | K8S_THROTTLED        |
//! | 5xx                     | 502  | K8S_UPSTREAM_ERROR   |
//! | transport / TLS / DNS   | 502  | K8S_UPSTREAM_ERROR   |
//! | no client configured    | 503  | CLUSTER_DISCONNECTED |

use platform_common::error::AppError;

use crate::list;

pub fn disconnected(reason: impl Into<String>) -> AppError {
    AppError::ClusterDisconnected(reason.into())
}

/// Extract the message the API server sent, falling back to the reason.
fn status_message(status: &kube::core::Status) -> String {
    if !status.message.is_empty() {
        status.message.clone()
    } else if !status.reason.is_empty() {
        status.reason.clone()
    } else {
        format!("kubernetes status {}", status.code)
    }
}

pub fn map(err: kube::Error) -> AppError {
    match err {
        kube::Error::Api(status) => match status.code {
            400 | 422 => AppError::KubeInvalid(status_message(&status)),
            403 => AppError::KubeForbidden(status_message(&status)),
            404 => AppError::KubeNotFound(status_message(&status)),
            409 => AppError::KubeConflict(status_message(&status)),
            429 => AppError::KubeThrottled(status_message(&status)),
            code if code >= 500 => AppError::KubeUpstream(status_message(&status)),
            _ => AppError::KubeUpstream(status_message(&status)),
        },
        // Transport-level failures: connection reset, TLS, DNS, timeout.
        other => {
            tracing::warn!(error = %other, "kubernetes transport error");
            AppError::KubeUpstream(other.to_string())
        }
    }
}

/// Resolve the ambient (boot-time) cluster client. M2's per-request handler
/// path (`client_for`) takes an explicit cluster id + principal; this helper
/// is the single-cluster fallback used while the `{cluster}` route surface is
/// being rolled out (L3a). A missing/disconnected channel surfaces as 503.
pub fn client(state: &platform_core::CoreState) -> Result<kube::Client, AppError> {
    state
        .kube
        .client_for(platform_core::kube_registry::AMBIENT, &system_principal())
}

/// A synthetic principal for ambient/system-initiated calls (the `{cluster}`
/// surface not yet threaded through handlers). Real per-request callers pass
/// the authenticated principal; this exists only for the transitional path.
fn system_principal() -> platform_common::principal::Principal {
    use platform_common::principal::{IdentitySource, Principal};
    Principal {
        user_id: uuid::Uuid::nil(),
        subject: "system:platform".into(),
        display_name: "platform".into(),
        email: None,
        source: IdentitySource::Oidc,
        groups: vec![],
        tenant_scope: None,
        jti: None,
    }
}

/// Resolve a client for a specific cluster + authenticated principal. This is
/// the L3+ handler path: every namespaced handler will pass the cluster id
/// from the route and the principal from the auth middleware.
pub fn client_for(
    state: &platform_core::CoreState,
    cluster_id: uuid::Uuid,
    principal: &platform_common::principal::Principal,
) -> Result<kube::Client, AppError> {
    state.kube.client_for(cluster_id, principal)
}

/// True when retrying the *same idempotent request* may succeed: transport
/// failures, 429 and 5xx. Never retries 4xx (they are deterministic).
pub fn is_transient(err: &kube::Error) -> bool {
    match err {
        kube::Error::Api(status) => status.code == 429 || status.code >= 500,
        _ => true,
    }
}

/// Build a 503 for a mid-request channel loss.
pub use list::continue_token_invalid;
