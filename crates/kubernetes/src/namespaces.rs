//! Namespace list, detail with a resource-usage view, and create/delete.
//!
//! The usage view aggregates *live* pod specs (container requests/limits) and
//! ResourceQuota objects from the API server at request time — nothing is
//! stored, nothing is fabricated: clusters without metrics-server still get
//! truthful numbers because requests/limits come from pod specs, not metrics.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use k8s_openapi::api::core::v1::{Namespace, Pod, ResourceQuota};
use kube::{
    Api,
    api::{DeleteParams, PostParams},
};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    error,
    list::{ListEnvelope, ListQuery},
    quantity, retry,
};

#[derive(Debug, Serialize, ToSchema)]
pub struct NamespaceUsage {
    /// Pods by phase (Running, Pending, ...).
    pub pod_count: usize,
    pub pods_running: usize,
    /// Sum of container CPU requests in millicores (from pod specs).
    pub cpu_requests_millicores: i64,
    /// Sum of container memory requests in bytes (from pod specs).
    pub memory_requests_bytes: i64,
    /// ResourceQuota objects active in this namespace (live).
    #[schema(value_type = Vec<Object>)]
    pub quotas: Vec<ResourceQuota>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NamespaceDetail {
    #[schema(value_type = Object)]
    pub namespace: Namespace,
    pub usage: NamespaceUsage,
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/namespaces",
    params(ListQuery),
    responses(
        (status = 200, description = "Namespace list", body = ListEnvelope<serde_json::Value>),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn list_namespaces(
    State(state): State<CoreState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<ListEnvelope<Namespace>>, AppError> {
    let client = error::client(&state)?;
    let api: Api<Namespace> = Api::all(client);
    let params = query.list_params()?;
    let list = retry::read(|| api.list(&params)).await?;
    Ok(Json(ListEnvelope::from_object_list(list)))
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/namespaces/{name}",
    params(("name" = String, Path, description = "Namespace name")),
    responses(
        (status = 200, description = "Namespace detail with usage view", body = NamespaceDetail),
        (status = 404, description = "Namespace not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn get_namespace(
    State(state): State<CoreState>,
    Path(name): Path<String>,
) -> Result<Json<NamespaceDetail>, AppError> {
    let client = error::client(&state)?;
    let namespaces: Api<Namespace> = Api::all(client.clone());
    let namespace = retry::read(|| namespaces.get(&name)).await?;

    let pods: Api<Pod> = Api::namespaced(client.clone(), &name);
    let pod_params = kube::api::ListParams::default();
    let pod_list = retry::read(|| pods.list(&pod_params)).await?;
    let mut usage = NamespaceUsage {
        pod_count: pod_list.items.len(),
        pods_running: pod_list
            .items
            .iter()
            .filter(|p| p.status.as_ref().and_then(|s| s.phase.as_deref()) == Some("Running"))
            .count(),
        cpu_requests_millicores: 0,
        memory_requests_bytes: 0,
        quotas: Vec::new(),
    };
    for pod in &pod_list.items {
        let Some(spec) = &pod.spec else { continue };
        for container in &spec.containers {
            if let Some(requirements) = &container.resources
                && let Some(requests) = &requirements.requests
            {
                if let Some(cpu) = requests.get("cpu")
                    && let Some(milli) = quantity::cpu_to_millicores(&cpu.0)
                {
                    usage.cpu_requests_millicores += milli;
                }
                if let Some(mem) = requests.get("memory")
                    && let Some(bytes) = quantity::memory_to_bytes(&mem.0)
                {
                    usage.memory_requests_bytes += bytes;
                }
            }
        }
    }

    let quotas: Api<ResourceQuota> = Api::namespaced(client, &name);
    let quota_params = kube::api::ListParams::default();
    usage.quotas = retry::read(|| quotas.list(&quota_params)).await?.items;

    Ok(Json(NamespaceDetail { namespace, usage }))
}

/// Body for namespace creation.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct CreateNamespace {
    pub name: String,
    #[serde(default)]
    pub labels: std::collections::BTreeMap<String, String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/kubernetes/namespaces",
    request_body = CreateNamespace,
    responses(
        (status = 201, description = "Namespace created", body = serde_json::Value),
        (status = 409, description = "Namespace already exists", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn create_namespace(
    State(state): State<CoreState>,
    Json(body): Json<CreateNamespace>,
) -> Result<(axum::http::StatusCode, Json<Namespace>), AppError> {
    if body.name.is_empty()
        || !body
            .name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(AppError::Validation(
            "namespace name must be a DNS-1123 label".to_string(),
        ));
    }
    let client = error::client(&state)?;
    let api: Api<Namespace> = Api::all(client);
    let namespace = Namespace {
        metadata: kube::core::ObjectMeta {
            name: Some(body.name),
            labels: (!body.labels.is_empty()).then_some(body.labels),
            ..Default::default()
        },
        ..Default::default()
    };
    let created = api
        .create(&PostParams::default(), &namespace)
        .await
        .map_err(error::map)?;
    Ok((axum::http::StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/kubernetes/namespaces/{name}",
    params(("name" = String, Path, description = "Namespace name")),
    responses(
        (status = 200, description = "Namespace deletion accepted", body = serde_json::Value),
        (status = 404, description = "Namespace not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn delete_namespace(
    State(state): State<CoreState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let client = error::client(&state)?;
    let api: Api<Namespace> = Api::all(client);
    api.delete(&name, &DeleteParams::default())
        .await
        .map_err(error::map)?;
    Ok(Json(serde_json::json!({ "deleted": name })))
}
