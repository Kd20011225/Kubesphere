//! The typed-resource table — the single source of truth for which
//! Kubernetes kinds the platform exposes CRUD for. ONE macro table drives:
//!
//! 1. axum route registration (via [`crate::route_table`]),
//! 2. the route manifest ([`crate::route_manifest`]), which
//!    `tests/openapi_coverage.rs` diffs against the OpenAPI document in both
//!    directions,
//! 3. the per-resource OpenAPI path entries (doc-only functions generated
//!    here — Kubernetes objects are documented as free-form `Object` schemas;
//!    their shapes are owned by the upstream API conventions).
//!
//! Secrets are deliberately NOT in this table: their handlers sanitize every
//! response to metadata-only (see `secrets.rs`).

use axum::routing::{MethodRouter, delete, get, patch, post, put};
use platform_core::CoreState;

use crate::workloads;

/// One route: path, HTTP method, handler stack. The method string is only
/// used for the manifest/OpenAPI cross-check; axum routing uses the
/// `MethodRouter`.
pub type RouteSpec = (&'static str, &'static str, MethodRouter<CoreState>);

/// Mode `full` = list/create/get/replace/patch/delete.
/// Mode `read_delete` = list/get/delete (pods: creation belongs to
/// controllers or YAML apply; in-place updates are deliberately not offered).
macro_rules! for_each_resource {
    ($mac:ident) => {
        $mac! {
            (k8s_openapi::api::apps::v1::Deployment, deployments,
                "/kubernetes/deployments",
                "/api/v1/kubernetes/deployments", "/api/v1/kubernetes/deployments/{ns}/{name}", full);
            (k8s_openapi::api::apps::v1::StatefulSet, statefulsets,
                "/kubernetes/statefulsets",
                "/api/v1/kubernetes/statefulsets", "/api/v1/kubernetes/statefulsets/{ns}/{name}", full);
            (k8s_openapi::api::apps::v1::DaemonSet, daemonsets,
                "/kubernetes/daemonsets",
                "/api/v1/kubernetes/daemonsets", "/api/v1/kubernetes/daemonsets/{ns}/{name}", full);
            (k8s_openapi::api::batch::v1::Job, jobs,
                "/kubernetes/jobs",
                "/api/v1/kubernetes/jobs", "/api/v1/kubernetes/jobs/{ns}/{name}", full);
            (k8s_openapi::api::batch::v1::CronJob, cronjobs,
                "/kubernetes/cronjobs",
                "/api/v1/kubernetes/cronjobs", "/api/v1/kubernetes/cronjobs/{ns}/{name}", full);
            (k8s_openapi::api::core::v1::Service, services,
                "/kubernetes/services",
                "/api/v1/kubernetes/services", "/api/v1/kubernetes/services/{ns}/{name}", full);
            (k8s_openapi::api::networking::v1::Ingress, ingresses,
                "/kubernetes/ingresses",
                "/api/v1/kubernetes/ingresses", "/api/v1/kubernetes/ingresses/{ns}/{name}", full);
            (k8s_openapi::api::core::v1::ConfigMap, configmaps,
                "/kubernetes/configmaps",
                "/api/v1/kubernetes/configmaps", "/api/v1/kubernetes/configmaps/{ns}/{name}", full);
            (k8s_openapi::api::core::v1::PersistentVolumeClaim, persistentvolumeclaims,
                "/kubernetes/persistentvolumeclaims",
                "/api/v1/kubernetes/persistentvolumeclaims", "/api/v1/kubernetes/persistentvolumeclaims/{ns}/{name}", full);
            (k8s_openapi::api::core::v1::Pod, pods,
                "/kubernetes/pods",
                "/api/v1/kubernetes/pods", "/api/v1/kubernetes/pods/{ns}/{name}", read_delete);
        }
    };
}

// --- route registration -----------------------------------------------------

macro_rules! push_one_resource {
    ($t:ident, $ty:ty, $route:literal, full) => {
        $t.push(($route, "GET", get(workloads::list_resources::<$ty>)));
        $t.push(($route, "POST", post(workloads::create_resource::<$ty>)));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "GET",
            get(workloads::get_resource::<$ty>),
        ));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "PUT",
            put(workloads::replace_resource::<$ty>),
        ));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "PATCH",
            patch(workloads::patch_resource::<$ty>),
        ));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "DELETE",
            delete(workloads::delete_resource::<$ty>),
        ));
    };
    ($t:ident, $ty:ty, $route:literal, read_delete) => {
        $t.push(($route, "GET", get(workloads::list_resources::<$ty>)));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "GET",
            get(workloads::get_resource::<$ty>),
        ));
        $t.push((
            concat!($route, "/{ns}/{name}"),
            "DELETE",
            delete(workloads::delete_resource::<$ty>),
        ));
    };
}

macro_rules! gen_resource_routes {
    ($( ($ty:ty, $name:ident, $route:literal, $api_list:literal, $api_item:literal, $mode:tt) );* $(;)?) => {
        /// All routes of the typed resources, derived from the table above.
        #[allow(clippy::vec_init_then_push)]
        pub fn resource_routes() -> Vec<RouteSpec> {
            let mut t: Vec<RouteSpec> = Vec::new();
            $( push_one_resource!(t, $ty, $route, $mode); )*
            t
        }
    };
}

// --- OpenAPI doc entries ----------------------------------------------------

/// Doc-only functions: never routed, only carrying `utoipa::path` metadata so
/// every served route appears in the OpenAPI document. Kubernetes objects are
/// `Object` schemas; the platform envelope types are fully typed elsewhere.
macro_rules! gen_doc_module {
    ($api_list:literal, $api_item:literal, full) => {
        #[utoipa::path(
            get, path = $api_list, params(crate::list::ListQuery),
            responses(
                (status = 200, description = "Object list (API-server shape)", body = crate::list::ListEnvelope<serde_json::Value>),
                (status = 403, description = "RBAC denied", body = platform_common::error::ErrorBody),
                (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn list_doc() {}

        #[utoipa::path(
            post, path = $api_list, params(crate::workloads::WriteQuery),
            request_body(content = serde_json::Value, content_type = "application/json"),
            responses(
                (status = 201, description = "Created object", body = serde_json::Value),
                (status = 403, description = "RBAC denied or writes disabled", body = platform_common::error::ErrorBody),
                (status = 409, description = "Already exists", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn create_doc() {}

        #[utoipa::path(
            get, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path)),
            responses(
                (status = 200, description = "Object detail (API-server shape)", body = serde_json::Value),
                (status = 404, description = "Not found", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn get_doc() {}

        #[utoipa::path(
            put, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path), crate::workloads::WriteQuery),
            request_body(content = serde_json::Value, content_type = "application/json"),
            responses(
                (status = 200, description = "Replaced object", body = serde_json::Value),
                (status = 400, description = "Missing metadata.resourceVersion", body = platform_common::error::ErrorBody),
                (status = 409, description = "Stale resourceVersion (optimistic concurrency)", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn replace_doc() {}

        #[utoipa::path(
            patch, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path), crate::workloads::WriteQuery),
            request_body(content = serde_json::Value, content_type = "application/json"),
            responses(
                (status = 200, description = "Patched object", body = serde_json::Value),
                (status = 404, description = "Not found", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn patch_doc() {}

        #[utoipa::path(
            delete, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path), crate::workloads::WriteQuery),
            responses(
                (status = 200, description = "Deleted", body = serde_json::Value),
                (status = 404, description = "Not found", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn delete_doc() {}

        #[derive(utoipa::OpenApi)]
        #[openapi(paths(list_doc, create_doc, get_doc, replace_doc, patch_doc, delete_doc))]
        pub struct ResourceApiDoc;
    };
    ($api_list:literal, $api_item:literal, read_delete) => {
        #[utoipa::path(
            get, path = $api_list, params(crate::list::ListQuery),
            responses(
                (status = 200, description = "Object list (API-server shape)", body = crate::list::ListEnvelope<serde_json::Value>),
                (status = 403, description = "RBAC denied", body = platform_common::error::ErrorBody),
                (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn list_doc() {}

        #[utoipa::path(
            get, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path)),
            responses(
                (status = 200, description = "Object detail (API-server shape)", body = serde_json::Value),
                (status = 404, description = "Not found", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn get_doc() {}

        #[utoipa::path(
            delete, path = $api_item,
            params(("ns" = String, Path), ("name" = String, Path), crate::workloads::WriteQuery),
            responses(
                (status = 200, description = "Deleted", body = serde_json::Value),
                (status = 404, description = "Not found", body = platform_common::error::ErrorBody),
            ),
            tag = "kubernetes"
        )]
        pub fn delete_doc() {}

        #[derive(utoipa::OpenApi)]
        #[openapi(paths(list_doc, get_doc, delete_doc))]
        pub struct ResourceApiDoc;
    };
}

macro_rules! gen_resource_docs {
    ($( ($ty:ty, $name:ident, $route:literal, $api_list:literal, $api_item:literal, $mode:tt) );* $(;)?) => {
        $(
            pub mod $name {
                gen_doc_module!($api_list, $api_item, $mode);
            }
        )*

        /// One OpenAPI fragment per typed resource, ready to merge into the
        /// extension document.
        pub fn resources_openapi() -> Vec<utoipa::openapi::OpenApi> {
            use utoipa::OpenApi;
            vec![ $( $name::ResourceApiDoc::openapi() ),* ]
        }
    };
}

for_each_resource!(gen_resource_routes);
for_each_resource!(gen_resource_docs);
