//! `GET /kubernetes/cluster` — connectivity state, server version and a few
//! live counts for the overview page. All data comes from the API server at
//! request time.

use axum::{Json, extract::State};
use k8s_openapi::api::core::v1::{Namespace, Node};
use kube::{Api, api::ListParams};
use platform_common::error::AppError;
use platform_core::{CoreState, kube_channel::ConnState};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{error, retry};

#[derive(Debug, Serialize, ToSchema)]
pub struct ClusterStatus {
    /// Connectivity state of the core-owned channel (`connected`,
    /// `connecting`, `disconnected`, `disabled`).
    pub connectivity: ConnState,
    /// Kubernetes server version, when reachable.
    #[schema(nullable = false)]
    pub version: Option<String>,
    /// Live node count, when reachable.
    #[schema(nullable = false)]
    pub nodes: Option<usize>,
    /// Live namespace count, when reachable.
    #[schema(nullable = false)]
    pub namespaces: Option<usize>,
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/cluster",
    responses(
        (status = 200, description = "Cluster connectivity and version", body = ClusterStatus),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn cluster_status(
    State(state): State<CoreState>,
) -> Result<Json<ClusterStatus>, AppError> {
    let client = error::client(&state)?;
    let connectivity = state.kube.state();

    let (version, nodes, namespaces) = if matches!(connectivity, ConnState::Connected { .. }) {
        let version = match &connectivity {
            ConnState::Connected { version, .. } => Some(version.clone()),
            _ => None,
        };
        let node_api: Api<Node> = Api::all(client.clone());
        let ns_api: Api<Namespace> = Api::all(client.clone());
        let node_count = retry::read(|| async {
            node_api
                .list(&ListParams::default().limit(500))
                .await
                .map(|l| l.items.len())
        })
        .await
        .ok();
        let ns_count = retry::read(|| async {
            ns_api
                .list(&ListParams::default().limit(500))
                .await
                .map(|l| l.items.len())
        })
        .await
        .ok();
        (version, node_count, ns_count)
    } else {
        (None, None, None)
    };

    Ok(Json(ClusterStatus {
        connectivity,
        version,
        nodes,
        namespaces,
    }))
}
