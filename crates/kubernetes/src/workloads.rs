//! Generic CRUD for namespaced Kubernetes workload resources plus the
//! deployment-specific rollout actions (image update, rollback).
//!
//! Write semantics (ADR 0003): every mutation goes straight to the API
//! server. `PUT` (replace) requires the caller to send the object's current
//! `metadata.resourceVersion`; a stale version fails with 409 K8S_CONFLICT —
//! that *is* the optimistic-concurrency mechanism. `PATCH` is a JSON merge /
//! strategic-merge patch for clients that deliberately want last-writer-wins.
//! All write endpoints accept `?dry_run=All`, validated server-side by the
//! API server without persisting anything.

use std::fmt::Debug;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use k8s_openapi::api::apps::v1::{Deployment, ReplicaSet};
use kube::{
    Api, Resource,
    api::{DeleteParams, Patch, PatchParams, PostParams},
    core::NamespaceResourceScope,
};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use utoipa::ToSchema;

use crate::{
    error,
    list::{ListEnvelope, ListQuery},
    retry,
};

/// Common write query parameters.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WriteQuery {
    /// `All` = server-side dry run: validate and return the object without
    /// persisting it.
    pub dry_run: Option<String>,
}

impl WriteQuery {
    fn post_params(&self) -> PostParams {
        PostParams {
            dry_run: self.dry_run.as_deref() == Some("All"),
            ..PostParams::default()
        }
    }
    fn patch_params(&self) -> PatchParams {
        PatchParams {
            dry_run: self.dry_run.as_deref() == Some("All"),
            ..PatchParams::default()
        }
    }
    fn delete_params(&self) -> DeleteParams {
        DeleteParams {
            dry_run: self.dry_run.as_deref() == Some("All"),
            ..DeleteParams::default()
        }
    }
}

fn api_for<K: Resource<DynamicType = (), Scope = NamespaceResourceScope>>(
    client: &kube::Client,
    namespace: Option<&str>,
) -> Api<K> {
    match namespace {
        Some(ns) => Api::namespaced(client.clone(), ns),
        None => Api::all(client.clone()),
    }
}

pub async fn list_impl<K>(
    state: &CoreState,
    query: &ListQuery,
) -> Result<Json<ListEnvelope<K>>, AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    let api = api_for::<K>(&client, query.namespace.as_deref());
    let params = query.list_params()?;
    let list = retry::read(|| api.list(&params)).await?;
    Ok(Json(ListEnvelope::from_object_list(list)))
}

pub async fn get_impl<K>(state: &CoreState, ns: &str, name: &str) -> Result<Json<K>, AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    let api = Api::<K>::namespaced(client, ns);
    Ok(Json(retry::read(|| api.get(name)).await?))
}

pub async fn create_impl<K>(
    state: &CoreState,
    query: &WriteQuery,
    body: K,
) -> Result<(StatusCode, Json<K>), AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    let ns = body
        .meta()
        .namespace
        .clone()
        .ok_or_else(|| AppError::Validation("metadata.namespace is required".to_string()))?;
    if body.meta().name.as_deref().unwrap_or_default().is_empty() {
        return Err(AppError::Validation(
            "metadata.name is required".to_string(),
        ));
    }
    let api = Api::<K>::namespaced(client, &ns);
    let created = api
        .create(&query.post_params(), &body)
        .await
        .map_err(error::map)?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `PUT` replace: the body must carry the current `resourceVersion`; a stale
/// one fails at the API server with 409 (mapped to K8S_CONFLICT).
pub async fn replace_impl<K>(
    state: &CoreState,
    query: &WriteQuery,
    ns: &str,
    name: &str,
    mut body: K,
) -> Result<Json<K>, AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    if body.meta().resource_version.is_none() {
        return Err(AppError::Validation(
            "metadata.resourceVersion is required for replace (optimistic concurrency)".to_string(),
        ));
    }
    body.meta_mut().name = Some(name.to_string());
    body.meta_mut().namespace = Some(ns.to_string());
    let api = Api::<K>::namespaced(client, ns);
    let replaced = api
        .replace(name, &query.post_params(), &body)
        .await
        .map_err(error::map)?;
    Ok(Json(replaced))
}

/// `PATCH`: JSON merge patch (`application/merge-patch+json`).
pub async fn patch_impl<K>(
    state: &CoreState,
    query: &WriteQuery,
    ns: &str,
    name: &str,
    patch: serde_json::Value,
) -> Result<Json<K>, AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    let api = Api::<K>::namespaced(client, ns);
    let patched = api
        .patch(name, &query.patch_params(), &Patch::Merge(patch))
        .await
        .map_err(error::map)?;
    Ok(Json(patched))
}

pub async fn delete_impl<K>(
    state: &CoreState,
    query: &WriteQuery,
    ns: &str,
    name: &str,
) -> Result<Json<serde_json::Value>, AppError>
where
    K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let client = error::client(state)?;
    let api = Api::<K>::namespaced(client, ns);
    api.delete(name, &query.delete_params())
        .await
        .map_err(error::map)?;
    Ok(Json(
        serde_json::json!({ "deleted": name, "namespace": ns }),
    ))
}

// --- axum handler shims (per-resource generics instantiated at the router) ---

macro_rules! handlers {
    ($list:ident, $get:ident, $create:ident, $replace:ident, $patch:ident, $delete:ident) => {
        pub async fn $list<K>(
            State(state): State<CoreState>,
            Query(query): Query<ListQuery>,
        ) -> Result<Json<ListEnvelope<K>>, AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            list_impl::<K>(&state, &query).await
        }

        pub async fn $get<K>(
            State(state): State<CoreState>,
            Path((ns, name)): Path<(String, String)>,
        ) -> Result<Json<K>, AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            get_impl::<K>(&state, &ns, &name).await
        }

        pub async fn $create<K>(
            State(state): State<CoreState>,
            Query(query): Query<WriteQuery>,
            Json(body): Json<K>,
        ) -> Result<(StatusCode, Json<K>), AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            create_impl::<K>(&state, &query, body).await
        }

        pub async fn $replace<K>(
            State(state): State<CoreState>,
            Path((ns, name)): Path<(String, String)>,
            Query(query): Query<WriteQuery>,
            Json(body): Json<K>,
        ) -> Result<Json<K>, AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            replace_impl::<K>(&state, &query, &ns, &name, body).await
        }

        pub async fn $patch<K>(
            State(state): State<CoreState>,
            Path((ns, name)): Path<(String, String)>,
            Query(query): Query<WriteQuery>,
            Json(patch): Json<serde_json::Value>,
        ) -> Result<Json<K>, AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            patch_impl::<K>(&state, &query, &ns, &name, patch).await
        }

        pub async fn $delete<K>(
            State(state): State<CoreState>,
            Path((ns, name)): Path<(String, String)>,
            Query(query): Query<WriteQuery>,
        ) -> Result<Json<serde_json::Value>, AppError>
        where
            K: Resource<DynamicType = (), Scope = NamespaceResourceScope>
                + Clone
                + Debug
                + Serialize
                + DeserializeOwned,
        {
            delete_impl::<K>(&state, &query, &ns, &name).await
        }
    };
}

handlers!(
    list_resources,
    get_resource,
    create_resource,
    replace_resource,
    patch_resource,
    delete_resource
);

// --- Deployment rollout actions -----------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct ImageUpdate {
    /// New image reference, e.g. `nginx:1.27`.
    pub image: String,
    /// Target container; defaults to the first container in the pod template.
    pub container: Option<String>,
}

/// Strategic-merge patch so only the named container's image changes.
#[utoipa::path(
    patch,
    path = "/api/v1/kubernetes/deployments/{ns}/{name}/image",
    params(("ns" = String, Path), ("name" = String, Path)),
    request_body = ImageUpdate,
    responses(
        (status = 200, description = "Updated deployment", body = serde_json::Value),
        (status = 404, description = "Deployment not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn update_deployment_image(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Json(body): Json<ImageUpdate>,
) -> Result<Json<Deployment>, AppError> {
    if body.image.trim().is_empty() {
        return Err(AppError::Validation("image must not be empty".to_string()));
    }
    let client = error::client(&state)?;
    let api = Api::<Deployment>::namespaced(client, &ns);

    let container = match &body.container {
        Some(c) => c.clone(),
        None => {
            let deploy = retry::read(|| api.get(&name)).await?;
            deploy
                .spec
                .and_then(|s| s.template.spec)
                .and_then(|p| p.containers.into_iter().next())
                .map(|c| c.name)
                .ok_or_else(|| {
                    AppError::Validation("deployment has no containers to update".to_string())
                })?
        }
    };

    let patch = serde_json::json!({
        "spec": { "template": { "spec": {
            "containers": [{ "name": container, "image": body.image }]
        } } }
    });
    let updated = api
        .patch(&name, &PatchParams::default(), &Patch::Strategic(patch))
        .await
        .map_err(error::map)?;
    Ok(Json(updated))
}

/// Roll back a deployment to its previous ReplicaSet revision — the same
/// mechanism `kubectl rollout undo` uses: find the ReplicaSet with the
/// previous `deployment.kubernetes.io/revision` owned by this deployment and
/// copy its pod template back into the deployment spec.
#[utoipa::path(
    post,
    path = "/api/v1/kubernetes/deployments/{ns}/{name}/rollback",
    params(("ns" = String, Path), ("name" = String, Path)),
    responses(
        (status = 200, description = "Deployment rolled back to the previous revision", body = serde_json::Value),
        (status = 404, description = "Deployment not found", body = platform_common::error::ErrorBody),
        (status = 409, description = "No previous revision to roll back to", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn rollback_deployment(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
) -> Result<Json<Deployment>, AppError> {
    let client = error::client(&state)?;
    let deployments = Api::<Deployment>::namespaced(client.clone(), &ns);
    let deploy = retry::read(|| deployments.get(&name)).await?;
    let uid = deploy
        .meta()
        .uid
        .clone()
        .ok_or_else(|| AppError::KubeUpstream("deployment has no uid".to_string()))?;
    let selector = deploy
        .spec
        .as_ref()
        .map(|s| s.selector.match_labels.clone().unwrap_or_default())
        .unwrap_or_default();
    if selector.is_empty() {
        return Err(AppError::Validation(
            "deployment selector is empty; cannot locate ReplicaSets".to_string(),
        ));
    }
    let label_selector = selector
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",");

    let replicasets = Api::<ReplicaSet>::namespaced(client, &ns);
    let params = kube::api::ListParams::default().labels(&label_selector);
    let mut owned: Vec<ReplicaSet> = retry::read(|| replicasets.list(&params))
        .await?
        .items
        .into_iter()
        .filter(|rs| {
            rs.meta().owner_references.as_ref().is_some_and(|owners| {
                owners
                    .iter()
                    .any(|o| o.uid == uid && o.kind == "Deployment")
            })
        })
        .collect();

    let revision = |rs: &ReplicaSet| -> i64 {
        rs.meta()
            .annotations
            .as_ref()
            .and_then(|a| a.get("deployment.kubernetes.io/revision"))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    };
    owned.sort_by_key(|rs| revision(rs));

    let previous = owned.iter().rev().nth(1).ok_or_else(|| {
        AppError::KubeConflict("no previous ReplicaSet revision to roll back to".to_string())
    })?;
    let template = previous
        .spec
        .as_ref()
        .and_then(|s| s.template.clone())
        .ok_or_else(|| {
            AppError::KubeUpstream("previous ReplicaSet has no pod template".to_string())
        })?;

    let patch = serde_json::json!({ "spec": { "template": template } });
    let updated = deployments
        .patch(&name, &PatchParams::default(), &Patch::Strategic(patch))
        .await
        .map_err(error::map)?;
    Ok(Json(updated))
}
