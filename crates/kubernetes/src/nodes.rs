//! Node list and detail. Nodes are cluster-scoped; the detail view also
//! lists the pods currently scheduled onto the node (field selector), which
//! is live API-server data, not a cached projection.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use k8s_openapi::api::core::v1::{Node, Pod};
use kube::{Api, api::ListParams};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    error,
    list::{ListEnvelope, ListQuery},
    retry,
};

#[derive(Debug, Serialize, ToSchema)]
pub struct NodeDetail {
    /// The node object as returned by the API server (labels, taints,
    /// capacity, allocatable, conditions, nodeInfo, addresses).
    #[schema(value_type = Object)]
    pub node: Node,
    /// Pods scheduled onto this node (field selector `spec.nodeName`).
    #[schema(value_type = Vec<Object>)]
    pub pods: Vec<Pod>,
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/nodes",
    params(ListQuery),
    responses(
        (status = 200, description = "Node list", body = ListEnvelope<serde_json::Value>),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn list_nodes(
    State(state): State<CoreState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<ListEnvelope<Node>>, AppError> {
    let client = error::client(&state)?;
    let api: Api<Node> = Api::all(client);
    let params = query.list_params()?;
    let list = retry::read(|| api.list(&params)).await?;
    Ok(Json(ListEnvelope::from_object_list(list)))
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/nodes/{name}",
    params(("name" = String, Path, description = "Node name")),
    responses(
        (status = 200, description = "Node detail with scheduled pods", body = NodeDetail),
        (status = 404, description = "Node not found", body = platform_common::error::ErrorBody),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn get_node(
    State(state): State<CoreState>,
    Path(name): Path<String>,
) -> Result<Json<NodeDetail>, AppError> {
    let client = error::client(&state)?;
    let nodes: Api<Node> = Api::all(client.clone());
    let node = retry::read(|| nodes.get(&name)).await?;

    let pods: Api<Pod> = Api::all(client);
    let selector = ListParams::default().fields(&format!("spec.nodeName={name}"));
    let pod_list = retry::read(|| pods.list(&selector)).await?;

    Ok(Json(NodeDetail {
        node,
        pods: pod_list.items,
    }))
}
