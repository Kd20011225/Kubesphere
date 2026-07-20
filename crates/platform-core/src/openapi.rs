//! Platform-wide OpenAPI assembly: the core document plus every extension's
//! fragment, served at `/api-docs/openapi.json`.
//!
//! The rendered document is also diffed against the checked-in
//! `api/openapi.json` in CI so spec changes are always reviewed.

use std::sync::Arc;

use axum::{Json, Router, extract::State, routing::get};
use platform_common::error::ErrorBody;
use utoipa::OpenApi;

/// Core-only fragment: platform info + shared schemas. Extensions merge in.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "K3s Platform API",
        version = "0.1.0",
        description = "Kubernetes management platform (core + extensions).\n\n\
            Conventions (ADR 0004): errors use the uniform `{code, message, request_id?}` \
            envelope; list endpoints use `page`/`page_size` and the `Page<T>` envelope; \
            all timestamps are RFC 3339 UTC; creation endpoints are idempotent via a \
            client-chosen key — same key + same payload replays the original resource, \
            same key + different payload returns 409 IDEMPOTENCY_CONFLICT.",
    ),
    components(schemas(ErrorBody))
)]
struct CoreApiDoc;

/// Merge the core document with every extension's fragment.
pub fn build_openapi(
    extensions: impl IntoIterator<Item = utoipa::openapi::OpenApi>,
) -> utoipa::openapi::OpenApi {
    let mut doc = CoreApiDoc::openapi();
    for ext in extensions {
        doc.merge(ext);
    }
    doc
}

/// Router serving the merged specification.
pub fn openapi_routes<S>(doc: utoipa::openapi::OpenApi) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api-docs/openapi.json", get(serve_openapi))
        .with_state(Arc::new(doc))
}

async fn serve_openapi(
    State(doc): State<Arc<utoipa::openapi::OpenApi>>,
) -> Json<utoipa::openapi::OpenApi> {
    Json((*doc).clone())
}
