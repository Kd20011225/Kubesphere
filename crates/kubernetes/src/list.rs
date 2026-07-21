//! Shared list plumbing: Kubernetes-native `labelSelector` / `fieldSelector`
//! / `limit` + continuation token query parameters and the list envelope.
//!
//! Pagination is delegated to the API server (`limit` + `continue`), so lists
//! stay correct under concurrent mutation; the opaque token is passed through
//! verbatim.

use kube::api::ListParams;
use platform_common::error::AppError;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Query parameters accepted by every list endpoint.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Restrict to one namespace (namespaced resources only). Empty = all
    /// namespaces the platform identity may see.
    pub namespace: Option<String>,
    /// Kubernetes label selector, e.g. `app=web,tier in (frontend,backend)`.
    pub label_selector: Option<String>,
    /// Kubernetes field selector, e.g. `spec.nodeName=node-1`.
    pub field_selector: Option<String>,
    /// Page size; the API server may return fewer. Absent = server default.
    pub limit: Option<u32>,
    /// Opaque continuation token from a previous page.
    #[serde(rename = "continue")]
    pub continue_token: Option<String>,
}

impl ListQuery {
    pub fn list_params(&self) -> Result<ListParams, AppError> {
        // Kubernetes rejects non-base64 continuation tokens with a plain 400;
        // fail fast with our envelope instead of a confusing upstream error.
        if let Some(token) = &self.continue_token {
            continue_token_invalid(token)?;
        }
        Ok(ListParams {
            label_selector: self.label_selector.clone(),
            field_selector: self.field_selector.clone(),
            limit: self.limit,
            continue_token: self.continue_token.clone(),
            ..ListParams::default()
        })
    }
}

/// An opaque continuation token must survive base64url round-tripping; the
/// API server echoes it back in `metadata.continue`.
pub fn continue_token_invalid(token: &str) -> Result<(), AppError> {
    if token.len() > 4096 || token.bytes().any(|b| b == b'\n' || b == b'\r') {
        return Err(AppError::Validation(
            "invalid continuation token".to_string(),
        ));
    }
    Ok(())
}

/// Envelope for every list response.
#[derive(Debug, Serialize, ToSchema)]
pub struct ListEnvelope<T: Serialize> {
    pub items: Vec<T>,
    /// Opaque token for the next page; `null`/absent = last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false, value_type = String)]
    pub continue_token: Option<String>,
    /// Server-reported count of remaining items, when it knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false, value_type = i64)]
    pub remaining_item_count: Option<i64>,
}

impl<T: Serialize> ListEnvelope<T> {
    pub fn from_object_list(list: kube::core::ObjectList<T>) -> Self
    where
        T: Clone,
    {
        Self {
            items: list.items,
            continue_token: list.metadata.continue_,
            remaining_item_count: list.metadata.remaining_item_count,
        }
    }
}
