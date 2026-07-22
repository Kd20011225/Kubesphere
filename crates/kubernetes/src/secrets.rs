//! Secrets are special: list and detail NEVER return values — only metadata
//! and the set of keys. Reading a value is an explicit, audited action:
//!
//! `POST /kubernetes/secrets/{ns}/{name}/reveal { "keys": [...] }`
//!
//! Before decoding anything, the platform performs a real permission check
//! against the API server (`SelfSubjectAccessReview`, verb `get` on the
//! secret) and emits a structured audit event on the `platform_audit` target
//! (searchable via the request id). M1 has no end-user authentication yet
//! (ADR 0005), so the review evaluates the platform identity; when user auth
//! lands, the same check runs with user impersonation and the audit event
//! gains the user subject. Denials are audited too.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use k8s_openapi::api::{authorization::v1::SelfSubjectAccessReview, core::v1::Secret};
use kube::{Api, api::PostParams};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    error,
    list::{ListEnvelope, ListQuery},
    retry, workloads,
};

/// Create a Secret. The response is a metadata-only summary — the API server
/// echoes back the full object (including base64 `data`), and that payload
/// must never leave the platform on an unaudited path.
#[utoipa::path(
    post,
    path = "/api/v1/kubernetes/secrets",
    params(workloads::WriteQuery),
    request_body(content = serde_json::Value, description = "Secret manifest (data/stringData accepted, never echoed back)"),
    responses(
        (status = 201, description = "Created Secret metadata (keys only, never values)", body = SecretSummary),
        (status = 403, description = "RBAC denied or writes disabled", body = platform_common::error::ErrorBody),
        (status = 409, description = "Secret already exists", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn create_secret(
    State(state): State<CoreState>,
    Query(query): Query<workloads::WriteQuery>,
    Json(body): Json<Secret>,
) -> Result<(StatusCode, Json<SecretSummary>), AppError> {
    let (status, Json(created)) = workloads::create_impl(&state, &query, body).await?;
    Ok((status, Json(summarize(&created))))
}

/// Replace a Secret (requires the current `resourceVersion`, like every
/// replace). Returns metadata only.
#[utoipa::path(
    put,
    path = "/api/v1/kubernetes/secrets/{ns}/{name}",
    params(("ns" = String, Path), ("name" = String, Path), workloads::WriteQuery),
    request_body(content = serde_json::Value, description = "Full Secret manifest with metadata.resourceVersion"),
    responses(
        (status = 200, description = "Replaced Secret metadata (keys only, never values)", body = SecretSummary),
        (status = 400, description = "Missing resourceVersion", body = platform_common::error::ErrorBody),
        (status = 409, description = "Stale resourceVersion", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn replace_secret(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Query(query): Query<workloads::WriteQuery>,
    Json(body): Json<Secret>,
) -> Result<Json<SecretSummary>, AppError> {
    let Json(replaced) = workloads::replace_impl(&state, &query, &ns, &name, body).await?;
    Ok(Json(summarize(&replaced)))
}

/// Merge-patch a Secret. Returns metadata only — patching a Secret must not
/// become a backdoor that reads its values back (the audited `reveal`
/// endpoint is the only value-reading path).
#[utoipa::path(
    patch,
    path = "/api/v1/kubernetes/secrets/{ns}/{name}",
    params(("ns" = String, Path), ("name" = String, Path), workloads::WriteQuery),
    request_body(content = serde_json::Value, description = "JSON merge patch"),
    responses(
        (status = 200, description = "Patched Secret metadata (keys only, never values)", body = SecretSummary),
        (status = 404, description = "Secret not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn patch_secret(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Query(query): Query<workloads::WriteQuery>,
    Json(patch): Json<serde_json::Value>,
) -> Result<Json<SecretSummary>, AppError> {
    let Json(patched) = workloads::patch_impl(&state, &query, &ns, &name, patch).await?;
    Ok(Json(summarize(&patched)))
}

/// Delete a Secret. The API server may return the deleted object in its
/// response; the platform discards it so no value ever crosses this path.
#[utoipa::path(
    delete,
    path = "/api/v1/kubernetes/secrets/{ns}/{name}",
    params(("ns" = String, Path), ("name" = String, Path), workloads::WriteQuery),
    responses(
        (status = 200, description = "Secret deleted", body = serde_json::Value),
        (status = 404, description = "Secret not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn delete_secret(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Query(query): Query<workloads::WriteQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    workloads::delete_impl::<Secret>(&state, &query, &ns, &name).await
}

/// Metadata-only view of a Secret. The `data`/`stringData` payloads are
/// never serialized into this type. `resource_version` is included so
/// clients can still do optimistic-concurrency replaces.
#[derive(Debug, Serialize, ToSchema)]
pub struct SecretSummary {
    pub name: String,
    pub namespace: String,
    #[serde(rename = "type")]
    #[schema(nullable = false)]
    pub secret_type: Option<String>,
    /// Key names only — never values.
    pub keys: Vec<String>,
    pub immutable: bool,
    #[schema(nullable = false)]
    pub resource_version: Option<String>,
    #[schema(nullable = false)]
    pub created_at: Option<String>,
}

fn summarize(secret: &Secret) -> SecretSummary {
    let mut keys: Vec<String> = secret
        .data
        .as_ref()
        .map(|d| d.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    SecretSummary {
        name: secret.metadata.name.clone().unwrap_or_default(),
        namespace: secret.metadata.namespace.clone().unwrap_or_default(),
        secret_type: secret.type_.clone(),
        keys,
        immutable: secret.immutable.unwrap_or(false),
        resource_version: secret.metadata.resource_version.clone(),
        created_at: secret
            .metadata
            .creation_timestamp
            .as_ref()
            .map(|t| t.0.to_string()),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/secrets",
    params(ListQuery),
    responses(
        (status = 200, description = "Secret metadata list (keys only, never values)", body = ListEnvelope<SecretSummary>),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn list_secrets(
    State(state): State<CoreState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<ListEnvelope<SecretSummary>>, AppError> {
    let client = error::client(&state)?;
    let api: Api<Secret> = match &query.namespace {
        Some(ns) => Api::namespaced(client, ns),
        None => Api::all(client),
    };
    let params = query.list_params()?;
    let list = retry::read(|| api.list(&params)).await?;
    Ok(Json(ListEnvelope {
        items: list.items.iter().map(summarize).collect(),
        continue_token: list.metadata.continue_,
        remaining_item_count: list.metadata.remaining_item_count,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/secrets/{ns}/{name}",
    params(("ns" = String, Path), ("name" = String, Path)),
    responses(
        (status = 200, description = "Secret metadata (keys only, never values)", body = SecretSummary),
        (status = 404, description = "Secret not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn get_secret(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
) -> Result<Json<SecretSummary>, AppError> {
    let client = error::client(&state)?;
    let api = Api::<Secret>::namespaced(client, &ns);
    let secret = retry::read(|| api.get(&name)).await?;
    Ok(Json(summarize(&secret)))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RevealRequest {
    /// Keys to reveal; absent = all keys. Names only, validated against the
    /// secret before decoding.
    pub keys: Option<Vec<String>>,
}

#[utoipa::path(
    post,
    path = "/api/v1/kubernetes/secrets/{ns}/{name}/reveal",
    params(("ns" = String, Path), ("name" = String, Path)),
    request_body = RevealRequest,
    responses(
        (status = 200, description = "Decoded secret values (audited action)", body = serde_json::Value),
        (status = 403, description = "Permission check failed", body = platform_common::error::ErrorBody),
        (status = 404, description = "Secret not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn reveal_secret(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Json(body): Json<RevealRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let client = error::client(&state)?;

    // 1. Real permission check against the API server.
    let review = SelfSubjectAccessReview {
        spec: k8s_openapi::api::authorization::v1::SelfSubjectAccessReviewSpec {
            resource_attributes: Some(k8s_openapi::api::authorization::v1::ResourceAttributes {
                group: Some(String::new()),
                resource: Some("secrets".to_string()),
                verb: Some("get".to_string()),
                namespace: Some(ns.clone()),
                name: Some(name.clone()),
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    let reviews: Api<SelfSubjectAccessReview> = Api::all(client.clone());
    let answer = reviews
        .create(&PostParams::default(), &review)
        .await
        .map_err(error::map)?;
    let allowed = answer.status.as_ref().map(|s| s.allowed).unwrap_or(false);

    // 2. Audit event — emitted for allowed AND denied attempts.
    tracing::info!(
        target: "platform_audit",
        action = "secret.reveal",
        namespace = %ns,
        name = %name,
        keys = ?body.keys,
        outcome = if allowed { "allowed" } else { "denied" },
        "audit: secret reveal requested"
    );
    if !allowed {
        let reason = answer
            .status
            .and_then(|s| s.reason)
            .unwrap_or_else(|| "access review denied".to_string());
        return Err(AppError::KubeForbidden(reason));
    }

    // 3. Fetch and decode only after the check passed.
    let api = Api::<Secret>::namespaced(client, &ns);
    let secret = retry::read(|| api.get(&name)).await?;
    let data = secret.data.unwrap_or_default();
    let requested: Vec<String> = match &body.keys {
        Some(keys) => keys.clone(),
        None => data.keys().cloned().collect(),
    };
    let mut values = serde_json::Map::new();
    for key in requested {
        match data.get(&key) {
            Some(bytes) => {
                values.insert(
                    key,
                    serde_json::Value::String(String::from_utf8_lossy(&bytes.0).into_owned()),
                );
            }
            None => {
                return Err(AppError::KubeNotFound(format!("secret has no key `{key}`")));
            }
        }
    }
    Ok(Json(serde_json::Value::Object(values)))
}
