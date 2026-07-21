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

pub mod apply;
pub mod cluster;
pub mod error;
pub mod events;
pub mod list;
pub mod logs;
pub mod namespaces;
pub mod network;
pub mod nodes;
pub mod openapi;
pub mod quantity;
pub mod retry;
pub mod secrets;
pub mod storage;
pub mod workloads;

use axum::{
    Router,
    routing::{get, patch, post},
};
use platform_core::CoreState;

/// All routes of the extension; mounted under `/api/v1` by the core.
pub fn routes() -> Router<CoreState> {
    Router::new()
        .route("/kubernetes/cluster", get(cluster::cluster_status))
        .route("/kubernetes/nodes", get(nodes::list_nodes))
        .route("/kubernetes/nodes/{name}", get(nodes::get_node))
        .route(
            "/kubernetes/namespaces",
            get(namespaces::list_namespaces).post(namespaces::create_namespace),
        )
        .route(
            "/kubernetes/namespaces/{name}",
            get(namespaces::get_namespace).delete(namespaces::delete_namespace),
        )
        .route("/kubernetes/events", get(events::list_events))
        .route(
            "/kubernetes/pods",
            get(workloads::list_resources::<k8s_openapi::api::core::v1::Pod>),
        )
        .route(
            "/kubernetes/pods/{ns}/{name}",
            get(workloads::get_resource::<k8s_openapi::api::core::v1::Pod>)
                .delete(workloads::delete_resource::<k8s_openapi::api::core::v1::Pod>),
        )
        .route("/kubernetes/pods/{ns}/{name}/log", get(logs::pod_log))
        .route("/kubernetes/apply", post(apply::apply_yaml))
        .merge(workload_routes())
        .merge(network::routes())
        .merge(storage::routes())
        .merge(secrets::routes())
}

/// Typed CRUD for the workload controllers. `pods` are read/delete only and
/// live on the parent router (logs hang off them).
fn workload_routes() -> Router<CoreState> {
    macro_rules! crud {
        ($router:expr, $path:literal, $ty:ty) => {
            $router
                .route(
                    $path,
                    get(workloads::list_resources::<$ty>).post(workloads::create_resource::<$ty>),
                )
                .route(
                    concat!($path, "/{ns}/{name}"),
                    get(workloads::get_resource::<$ty>)
                        .put(workloads::replace_resource::<$ty>)
                        .patch(workloads::patch_resource::<$ty>)
                        .delete(workloads::delete_resource::<$ty>),
                )
        };
    }

    use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
    use k8s_openapi::api::batch::v1::{CronJob, Job};

    let router = Router::new();
    let router = crud!(router, "/kubernetes/deployments", Deployment);
    let router = crud!(router, "/kubernetes/statefulsets", StatefulSet);
    let router = crud!(router, "/kubernetes/daemonsets", DaemonSet);
    let router = crud!(router, "/kubernetes/jobs", Job);
    let router = crud!(router, "/kubernetes/cronjobs", CronJob);

    // Deployment-specific actions used by the console rollout flow.
    router
        .route(
            "/kubernetes/deployments/{ns}/{name}/image",
            patch(workloads::update_deployment_image),
        )
        .route(
            "/kubernetes/deployments/{ns}/{name}/rollback",
            post(workloads::rollback_deployment),
        )
}
