//! OpenAPI fragment for the kubernetes extension. Kubernetes objects
//! themselves are documented as free-form `Object` schemas (their shapes are
//! owned by the upstream API conventions); the platform envelope types are
//! fully typed.

use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    paths(
        crate::cluster::cluster_status,
        crate::nodes::list_nodes,
        crate::nodes::get_node,
        crate::namespaces::list_namespaces,
        crate::namespaces::get_namespace,
        crate::namespaces::create_namespace,
        crate::namespaces::delete_namespace,
        crate::secrets::list_secrets,
        crate::secrets::get_secret,
        crate::secrets::reveal_secret,
        crate::events::list_events,
        crate::logs::pod_log,
        crate::apply::apply_yaml,
    ),
    components(schemas(
        crate::cluster::ClusterStatus,
        crate::nodes::NodeDetail,
        crate::namespaces::NamespaceDetail,
        crate::namespaces::NamespaceUsage,
        crate::namespaces::CreateNamespace,
        crate::secrets::SecretSummary,
        crate::secrets::RevealRequest,
        crate::apply::ApplyResult,
        crate::list::ListEnvelope<serde_json::Value>,
    ))
)]
pub struct KubernetesApiDoc;
