//! # kubernetes extension
//!
//! Single-cluster Kubernetes management APIs (M1). The cluster connection is
//! owned by `platform-core` (ADR 0002 — "对 Kubernetes API 的访问通道"); this
//! extension only translates HTTP <-> Kubernetes API calls.
//!
//! Data ownership (ADR 0003): every read is served from the API server (or the
//! core-owned watch status cache, which only tracks connectivity, never object
//! copies) and every write goes straight to the API server. Nothing here
//! touches PostgreSQL.
//!
//! Write gate: while the platform has no end-user authentication (ADR 0005),
//! all mutating methods (POST/PUT/PATCH/DELETE — including YAML apply and
//! secret reveal) are rejected with 403 KUBE_WRITES_DISABLED unless the
//! operator explicitly sets `KUBE_WRITES_ENABLED=true`.

pub mod apply;
pub mod cluster;
pub mod error;
pub mod events;
pub mod list;
pub mod logs;
pub mod namespaces;
pub mod nodes;
pub mod openapi;
pub mod quantity;
pub mod resources;
pub mod retry;
pub mod secrets;
pub mod workloads;

use axum::{
    Router,
    extract::Request,
    http::Method,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use platform_common::error::AppError;
use platform_core::CoreState;

use crate::resources::RouteSpec;

/// Rejects mutating methods when this instance runs read-only (the default).
async fn writes_guard(
    axum::extract::State(writes_enabled): axum::extract::State<bool>,
    req: Request,
    next: Next,
) -> Response {
    let is_read = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !writes_enabled && !is_read {
        return AppError::KubeWritesDisabled.into_response();
    }
    next.run(req).await
}

/// Every route this extension serves: the special-purpose endpoints plus the
/// typed-resource table (`resources.rs`). This is the single source of truth
/// for BOTH axum registration and the OpenAPI coverage test.
pub fn route_table() -> Vec<RouteSpec> {
    let mut t: Vec<RouteSpec> = vec![
        ("/kubernetes/cluster", "GET", get(cluster::cluster_status)),
        ("/kubernetes/nodes", "GET", get(nodes::list_nodes)),
        ("/kubernetes/nodes/{name}", "GET", get(nodes::get_node)),
        (
            "/kubernetes/namespaces",
            "GET",
            get(namespaces::list_namespaces),
        ),
        (
            "/kubernetes/namespaces",
            "POST",
            post(namespaces::create_namespace),
        ),
        (
            "/kubernetes/namespaces/{name}",
            "GET",
            get(namespaces::get_namespace),
        ),
        (
            "/kubernetes/namespaces/{name}",
            "DELETE",
            delete(namespaces::delete_namespace),
        ),
        ("/kubernetes/events", "GET", get(events::list_events)),
        (
            "/kubernetes/pods/{ns}/{name}/log",
            "GET",
            get(logs::pod_log),
        ),
        ("/kubernetes/apply", "POST", post(apply::apply_yaml)),
        (
            "/kubernetes/deployments/{ns}/{name}/image",
            "PATCH",
            patch(workloads::update_deployment_image),
        ),
        (
            "/kubernetes/deployments/{ns}/{name}/rollback",
            "POST",
            post(workloads::rollback_deployment),
        ),
        // Secrets: guarded handlers — every response is metadata-only; the
        // only value-reading path is the audited reveal endpoint.
        ("/kubernetes/secrets", "GET", get(secrets::list_secrets)),
        ("/kubernetes/secrets", "POST", post(secrets::create_secret)),
        (
            "/kubernetes/secrets/{ns}/{name}",
            "GET",
            get(secrets::get_secret),
        ),
        (
            "/kubernetes/secrets/{ns}/{name}",
            "PUT",
            put(secrets::replace_secret),
        ),
        (
            "/kubernetes/secrets/{ns}/{name}",
            "PATCH",
            patch(secrets::patch_secret),
        ),
        (
            "/kubernetes/secrets/{ns}/{name}",
            "DELETE",
            delete(secrets::delete_secret),
        ),
        (
            "/kubernetes/secrets/{ns}/{name}/reveal",
            "POST",
            post(secrets::reveal_secret),
        ),
    ];
    t.extend(resources::resource_routes());
    t
}

/// (path, method) pairs of every served route — consumed by
/// `tests/openapi_coverage.rs` to prove the OpenAPI document covers the real
/// API surface in both directions.
pub fn route_manifest() -> Vec<(&'static str, &'static str)> {
    route_table()
        .into_iter()
        .map(|(path, method, _)| (path, method))
        .collect()
}

/// All routes of the extension; mounted under `/api/v1` by the core.
/// `kube_writes_enabled` gates every mutating method (see module docs); it
/// mirrors `CoreState::kube_writes_enabled` (both come from the same config).
pub fn routes(kube_writes_enabled: bool) -> Router<CoreState> {
    // Fold per-method entries into one MethodRouter per path.
    let mut merged: Vec<(&'static str, axum::routing::MethodRouter<CoreState>)> = Vec::new();
    for (path, _method, method_router) in route_table() {
        match merged.iter_mut().find(|(p, _)| *p == path) {
            Some((_, existing)) => {
                let combined = std::mem::replace(existing, axum::routing::MethodRouter::new())
                    .merge(method_router);
                *existing = combined;
            }
            None => merged.push((path, method_router)),
        }
    }
    let mut router = Router::new();
    for (path, method_router) in merged {
        router = router.route(path, method_router);
    }
    router.layer(middleware::from_fn_with_state(
        kube_writes_enabled,
        writes_guard,
    ))
}
