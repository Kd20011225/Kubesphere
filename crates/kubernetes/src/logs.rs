//! Pod log retrieval. Proxied from the API server at request time;
//! `tail_lines` bounds the payload, `previous` reaches the pre-restart
//! container log for crash debugging.

use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{Api, api::LogParams};
use platform_common::error::AppError;
use platform_core::CoreState;
use serde::Deserialize;

use crate::error;

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogQuery {
    /// Container name; required when the pod has several containers.
    pub container: Option<String>,
    /// Lines from the end of the log. Bounded to keep responses sane.
    pub tail_lines: Option<i64>,
    /// Log of the previous (crashed) container instance.
    pub previous: Option<bool>,
    /// Prefix lines with RFC 3339 timestamps.
    pub timestamps: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/api/v1/kubernetes/pods/{ns}/{name}/log",
    params(("ns" = String, Path), ("name" = String, Path), LogQuery),
    responses(
        (status = 200, description = "Pod log (text/plain)", content_type = "text/plain"),
        (status = 400, description = "Bad log request (e.g. unknown container)", body = platform_common::error::ErrorBody),
        (status = 404, description = "Pod not found", body = platform_common::error::ErrorBody),
    ),
    tag = "kubernetes"
)]
pub async fn pod_log(
    State(state): State<CoreState>,
    Path((ns, name)): Path<(String, String)>,
    Query(query): Query<LogQuery>,
) -> Result<Response<String>, AppError> {
    let client = error::client(&state)?;
    let api = Api::<Pod>::namespaced(client, &ns);
    let params = LogParams {
        container: query.container,
        tail_lines: Some(query.tail_lines.unwrap_or(200).clamp(1, 5000)),
        previous: query.previous.unwrap_or(false),
        timestamps: query.timestamps.unwrap_or(false),
        ..LogParams::default()
    };
    let log = api.logs(&name, &params).await.map_err(error::map)?;
    Ok(Response::builder()
        .header("content-type", "text/plain; charset=utf-8")
        .body(log)
        .expect("log response"))
}
