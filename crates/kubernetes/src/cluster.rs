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
    /// Whether this instance allows cluster writes (KUBE_WRITES_ENABLED).
    /// The console uses it to hide write controls in read-only mode.
    pub write_enabled: bool,
}

/// Exact count by paging through the whole list via `continue` tokens.
/// Kubernetes' `remainingItemCount` is explicitly an *estimate* that may be
/// absent (`ListMeta.remainingItemCount` is optional and clients must not
/// depend on it) — summing the actual pages is the only way to report a
/// number we can stand behind. Pages are capped at MAX_COUNT_PAGES so a
/// pathological cluster cannot exhaust the request; if the cap is hit while
/// a continue token remains, the count is incomplete and we return an error
/// rather than silently reporting a truncated value.
const COUNT_PAGE_SIZE: u32 = 500;
const MAX_COUNT_PAGES: usize = 2000;

async fn count<K>(api: &Api<K>) -> Result<usize, kube::Error>
where
    K: kube::Resource<DynamicType = ()> + Clone + std::fmt::Debug + serde::de::DeserializeOwned,
{
    let mut total = 0usize;
    let mut continue_token: Option<String> = None;
    for _ in 0..MAX_COUNT_PAGES {
        let mut params = ListParams::default().limit(COUNT_PAGE_SIZE);
        if let Some(tok) = continue_token.as_deref() {
            params = params.continue_token(tok);
        }
        let list = api.list(&params).await?;
        total += list.items.len();
        continue_token = list.metadata.continue_;
        if continue_token
            .as_deref()
            .map(|t| t.is_empty())
            .unwrap_or(true)
        {
            return Ok(total);
        }
    }
    // Cap exhausted with pages still remaining: the count is not exact. Fail
    // loudly instead of returning a truncated number masquerading as exact.
    Err(kube::Error::Service(Box::new(std::io::Error::other(
        format!(
            "cluster object count exceeded {} pages ({} items seen); refusing to report a truncated count",
            MAX_COUNT_PAGES, total
        ),
    ))))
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
    let connectivity = state.kube.ambient_state().unwrap_or(ConnState::Disabled {
        reason: "no ambient cluster".to_string(),
    });

    let (version, nodes, namespaces) = if matches!(connectivity, ConnState::Connected { .. }) {
        let version = match &connectivity {
            ConnState::Connected { version, .. } => Some(version.clone()),
            _ => None,
        };
        let node_api: Api<Node> = Api::all(client.clone());
        let ns_api: Api<Namespace> = Api::all(client.clone());
        let node_count = retry::read(|| count(&node_api)).await.ok();
        let ns_count = retry::read(|| count(&ns_api)).await.ok();
        (version, node_count, ns_count)
    } else {
        (None, None, None)
    };

    Ok(Json(ClusterStatus {
        connectivity,
        version,
        nodes,
        namespaces,
        write_enabled: state.kube_writes_enabled,
    }))
}
