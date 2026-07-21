//! Kubernetes Events. Read-only, always live from the API server. Use
//! `?namespace=` plus `involved_object=` to scope events to one object
//! (translated into a field selector), or pass a raw `field_selector`.

use axum::{
    Json,
    extract::{Query, State},
};
use k8s_openapi::api::core::v1::Event;
use kube::Api;
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::Deserialize;

use crate::{
    error,
    list::{ListEnvelope, ListQuery},
    retry,
};

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EventQuery {
    /// Restrict to one namespace. Empty = all namespaces.
    pub namespace: Option<String>,
    /// Kubernetes label selector.
    pub label_selector: Option<String>,
    /// Kubernetes field selector (merged with `involved_object` if both set).
    pub field_selector: Option<String>,
    /// Page size.
    pub limit: Option<u32>,
    /// Opaque continuation token from a previous page.
    #[serde(rename = "continue")]
    pub continue_token: Option<String>,
    /// involvedObject.name shortcut; combined with `namespace` into a field
    /// selector.
    pub involved_object: Option<String>,
}

impl EventQuery {
    fn list_query(&self) -> ListQuery {
        ListQuery {
            namespace: self.namespace.clone(),
            label_selector: self.label_selector.clone(),
            field_selector: self.field_selector.clone(),
            limit: self.limit,
            continue_token: self.continue_token.clone(),
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/events",
    params(EventQuery),
    responses(
        (status = 200, description = "Event list", body = ListEnvelope<serde_json::Value>),
        (status = 503, description = "Cluster disconnected", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn list_events(
    State(state): State<CoreState>,
    Query(query): Query<EventQuery>,
) -> Result<Json<ListEnvelope<Event>>, AppError> {
    let client = error::client(&state)?;
    let api: Api<Event> = match &query.namespace {
        Some(ns) => Api::namespaced(client, ns),
        None => Api::all(client),
    };

    let mut params = query.list_query().list_params()?;
    if let Some(object) = &query.involved_object {
        let mut selector = format!("involvedObject.name={object}");
        if let Some(existing) = &params.field_selector {
            selector = format!("{existing},{selector}");
        }
        params.field_selector = Some(selector);
    }

    let list = retry::read(|| api.list(&params)).await?;
    Ok(Json(ListEnvelope::from_object_list(list)))
}
