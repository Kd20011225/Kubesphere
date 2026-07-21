//! Storage resources: ConfigMaps and PersistentVolumeClaims.
//! Secrets live in their own module — they have a guarded read path.

use axum::Router;
use k8s_openapi::api::core::v1::{ConfigMap, PersistentVolumeClaim};
use platform_core::CoreState;

use crate::workloads;

pub fn routes() -> Router<CoreState> {
    Router::new()
        .route(
            "/kubernetes/configmaps",
            axum::routing::get(workloads::list_resources::<ConfigMap>)
                .post(workloads::create_resource::<ConfigMap>),
        )
        .route(
            "/kubernetes/configmaps/{ns}/{name}",
            axum::routing::get(workloads::get_resource::<ConfigMap>)
                .put(workloads::replace_resource::<ConfigMap>)
                .patch(workloads::patch_resource::<ConfigMap>)
                .delete(workloads::delete_resource::<ConfigMap>),
        )
        .route(
            "/kubernetes/persistentvolumeclaims",
            axum::routing::get(workloads::list_resources::<PersistentVolumeClaim>)
                .post(workloads::create_resource::<PersistentVolumeClaim>),
        )
        .route(
            "/kubernetes/persistentvolumeclaims/{ns}/{name}",
            axum::routing::get(workloads::get_resource::<PersistentVolumeClaim>)
                .put(workloads::replace_resource::<PersistentVolumeClaim>)
                .patch(workloads::patch_resource::<PersistentVolumeClaim>)
                .delete(workloads::delete_resource::<PersistentVolumeClaim>),
        )
}
