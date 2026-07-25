//! YAML apply: `POST /kubernetes/apply?dry_run=All`
//!
//! Accepts a multi-document YAML body and applies every document with
//! **server-side apply** (field manager `k3s-platform`). Server-side apply
//! is idempotent by design — re-applying the same manifest converges to the
//! same object without 409 noise — which makes it the platform's idempotent
//! write path. GVK resolution goes through API-server discovery, so CRDs and
//! built-ins work alike. With `?dry_run=All` the API server validates and
//! returns the objects without persisting them.
//!
//! Multi-document semantics:
//! 1. **Parse**: every document must parse as YAML; a single malformed
//!    document fails the whole request (400) and nothing touches the cluster.
//! 2. **Validate**: every document is applied with `dry_run=All` first. Any
//!    validation failure (unknown kind, schema violation, RBAC, ...) fails
//!    the whole request and **nothing is persisted**.
//! 3. **Apply**: only then are the documents applied for real, in order.
//!    This phase is NOT transactional — a mid-flight failure (e.g. a field
//!    ownership conflict on document 3) leaves earlier documents applied,
//!    and the error message says exactly which document failed.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use kube::{
    Api, Client, ResourceExt,
    api::{Patch, PatchParams},
    core::{DynamicObject, GroupVersionKind},
    discovery,
};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error;

const FIELD_MANAGER: &str = "k3s-platform";

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ApplyQuery {
    /// `All` = validate without persisting.
    pub dry_run: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ApplyResult {
    pub kind: String,
    pub namespace: Option<String>,
    pub name: String,
    /// Server-side apply outcome as reported per object.
    pub applied: bool,
}

/// Split a multi-document YAML string into documents, skipping empties and
/// comment-only docs. Strict: one malformed document fails the whole request
/// (with its 1-based index) instead of being silently dropped.
fn split_documents(yaml: &str) -> Result<Vec<serde_yaml_ng::Value>, AppError> {
    let mut docs = Vec::new();
    for (idx, raw) in yaml.split("\n---").enumerate() {
        let trimmed = raw.trim().trim_start_matches("---").trim();
        if trimmed.is_empty() || trimmed.lines().all(|l| l.trim_start().starts_with('#')) {
            continue;
        }
        let doc = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(trimmed).map_err(|e| {
            AppError::Validation(format!("YAML document #{} is malformed: {e}", idx + 1))
        })?;
        if !doc.is_null() {
            docs.push(doc);
        }
    }
    Ok(docs)
}

#[utoipa::path(
    post,
    path = "/api/v1/kubernetes/apply",
    params(ApplyQuery),
    request_body(content = String, content_type = "application/yaml"),
    responses(
        (status = 200, description = "Per-document apply results", body = [ApplyResult]),
        (status = 400, description = "Invalid YAML or unknown resource kind", body = platform_common::error::ErrorBody),
        (status = 409, description = "Apply conflict (field ownership)", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn apply_yaml(
    State(state): State<CoreState>,
    Query(query): Query<ApplyQuery>,
    body: String,
) -> Result<(StatusCode, Json<Vec<ApplyResult>>), AppError> {
    let client = error::client(&state)?;
    let docs = split_documents(&body)?;
    if docs.is_empty() {
        return Err(AppError::Validation(
            "no YAML documents found in request body".to_string(),
        ));
    }
    let dry_run = query.dry_run.as_deref() == Some("All");

    // Phase 1: server-side dry run over ALL documents. Any failure aborts the
    // request before a single object is persisted.
    let validate_params = PatchParams {
        dry_run: true,
        field_manager: Some(FIELD_MANAGER.to_string()),
        force: true,
        ..PatchParams::default()
    };
    let mut validated = Vec::with_capacity(docs.len());
    for (idx, doc) in docs.iter().enumerate() {
        let result = apply_one(&client, doc.clone(), &validate_params)
            .await
            .map_err(|e| e.annotate(&format!("YAML document #{}", idx + 1)))?;
        validated.push(result);
    }
    if dry_run {
        return Ok((StatusCode::OK, Json(validated)));
    }

    // Phase 2: real apply, in document order. NOT transactional — the error
    // names the failing document and warns that earlier ones may be applied.
    let params = PatchParams {
        dry_run: false,
        field_manager: Some(FIELD_MANAGER.to_string()),
        force: true,
        ..PatchParams::default()
    };
    let mut results = Vec::with_capacity(docs.len());
    for (idx, doc) in docs.iter().enumerate() {
        let result = apply_one(&client, doc.clone(), &params)
            .await
            .map_err(|e| {
                e.annotate(&format!(
                "YAML document #{} (non-transactional: earlier documents may already be applied)",
                idx + 1
            ))
            })?;
        results.push(result);
    }
    Ok((StatusCode::OK, Json(results)))
}

async fn apply_one(
    client: &Client,
    doc: serde_yaml_ng::Value,
    params: &PatchParams,
) -> Result<ApplyResult, AppError> {
    let object: DynamicObject = serde_yaml_ng::from_value(doc)
        .map_err(|e| AppError::Validation(format!("invalid Kubernetes manifest: {e}")))?;

    let types = object
        .types
        .as_ref()
        .ok_or_else(|| AppError::Validation("manifest is missing apiVersion/kind".to_string()))?;
    let gvk = GroupVersionKind::try_from(types)
        .map_err(|_| AppError::Validation("manifest has an invalid apiVersion/kind".to_string()))?;

    // Resolve GVK -> resource (plural, scope) via API-server discovery so
    // built-ins and CRDs behave the same.
    let (resource, caps) = discovery::pinned_kind(client, &gvk)
        .await
        .map_err(|e| match e {
            kube::Error::Discovery(_) | kube::Error::Api(_) => error::map(e),
            other => AppError::KubeUpstream(other.to_string()),
        })?;

    let name = object.name_any();
    if name.is_empty() {
        return Err(AppError::Validation(
            "manifest is missing metadata.name".to_string(),
        ));
    }
    let namespace = object.metadata.namespace.clone();

    let api: Api<DynamicObject> = if caps.scope == discovery::Scope::Cluster {
        Api::all_with(client.clone(), &resource)
    } else {
        Api::namespaced_with(
            client.clone(),
            namespace.as_deref().unwrap_or("default"),
            &resource,
        )
    };

    api.patch(&name, params, &Patch::Apply(&object))
        .await
        .map_err(error::map)?;

    Ok(ApplyResult {
        kind: gvk.kind,
        namespace,
        name,
        applied: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_documents_skips_empties_and_comments() {
        let yaml = "# just a comment\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\n\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: b\n";
        let docs = split_documents(yaml).expect("valid yaml");
        assert_eq!(docs.len(), 2);
    }

    #[test]
    fn split_documents_rejects_malformed_document() {
        // A malformed second document must fail the whole request (naming the
        // document index) rather than being silently dropped — silently
        // dropping it would apply document 1 and report success.
        let yaml = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\n  bad: [unclosed\n";
        let err = split_documents(yaml).expect_err("must reject malformed doc");
        assert!(err.to_string().contains("document #2"), "{err}");
    }
}
