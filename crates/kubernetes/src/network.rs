//! Network resources: Services and Ingresses (typed CRUD via the generic
//! workload machinery).

use axum::Router;
use k8s_openapi::api::{core::v1::Service, networking::v1::Ingress};
use platform_core::CoreState;

use crate::workloads;

pub fn routes() -> Router<CoreState> {
    Router::new()
        .route(
            "/kubernetes/services",
            axum::routing::get(workloads::list_resources::<Service>)
                .post(workloads::create_resource::<Service>),
        )
        .route(
            "/kubernetes/services/{ns}/{name}",
            axum::routing::get(workloads::get_resource::<Service>)
                .put(workloads::replace_resource::<Service>)
                .patch(workloads::patch_resource::<Service>)
                .delete(workloads::delete_resource::<Service>),
        )
        .route(
            "/kubernetes/ingresses",
            axum::routing::get(workloads::list_resources::<Ingress>)
                .post(workloads::create_resource::<Ingress>),
        )
        .route(
            "/kubernetes/ingresses/{ns}/{name}",
            axum::routing::get(workloads::get_resource::<Ingress>)
                .put(workloads::replace_resource::<Ingress>)
                .patch(workloads::patch_resource::<Ingress>)
                .delete(workloads::delete_resource::<Ingress>),
        )
}
