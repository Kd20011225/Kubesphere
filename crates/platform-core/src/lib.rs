//! # platform-core
//!
//! The platform's HTTP backbone (see `docs/adr/0002-core-extension-boundary.md`):
//! routing, middleware stack, probes, metrics, OpenAPI assembly and graceful
//! shutdown. Core depends on no extension; the root binary composes core with
//! extensions.

pub mod extract;
pub mod health;
pub mod kube_channel;
pub mod kube_registry;
pub mod metrics;
pub mod middleware;
pub mod openapi;
pub mod shutdown;
pub mod state;
pub mod telemetry;
pub mod web;

use std::{net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::Body,
    http::{HeaderName, HeaderValue, Method, Request, Response, header},
    middleware::from_fn,
    routing::get,
};
use platform_common::config::Config;
use sqlx::PgPool;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};
use tracing::{Span, info};

use crate::middleware::RateLimiter;
pub use state::CoreState;

/// Tunables for the middleware stack, derived from [`Config`].
#[derive(Debug, Clone)]
pub struct MiddlewareConfig {
    pub request_timeout: Duration,
    pub body_limit_bytes: usize,
    pub cors_allowed_origins: Vec<String>,
    pub rate_limit_per_second: u32,
    /// Length of the fixed rate-limit window. Defaults to 1s (per-second
    /// limiting); tests use a longer window to stay wall-clock independent.
    pub rate_limit_window: Duration,
}

impl From<&Config> for MiddlewareConfig {
    fn from(c: &Config) -> Self {
        Self {
            request_timeout: c.request_timeout,
            body_limit_bytes: c.body_limit_bytes,
            cors_allowed_origins: c.cors_allowed_origins.clone(),
            rate_limit_per_second: c.rate_limit_per_second,
            rate_limit_window: Duration::from_secs(c.rate_limit_window_secs.max(1)),
        }
    }
}

/// Assemble the platform router.
///
/// Each extension router is mounted twice:
/// - under `/api/v1` (the canonical, versioned API), and
/// - at the root (legacy compatibility), with a `Deprecation: true` header.
///
/// Probes (`/livez`, `/readyz`), `/metrics` and the OpenAPI document live
/// outside the versioned API and skip the security middleware (so cluster
/// probes are never rate-limited).
pub fn build_router(
    state: CoreState,
    mw: &MiddlewareConfig,
    extensions: Vec<Router<CoreState>>,
    openapi: utoipa::openapi::OpenApi,
) -> Router {
    let mut api_v1 = Router::new();
    let mut legacy = Router::new();
    for ext in extensions {
        api_v1 = api_v1.merge(ext.clone());
        legacy = legacy.merge(ext);
    }

    let api_v1 = secure(api_v1, mw, state.clone());
    let legacy = secure(legacy, mw, state.clone()).layer(SetResponseHeaderLayer::if_not_present(
        HeaderName::from_static("deprecation"),
        HeaderValue::from_static("true"),
    ));

    Router::new()
        .nest("/api/v1", api_v1)
        .merge(legacy)
        .route("/livez", get(health::livez))
        .route("/readyz", get(health::readyz))
        .route("/metrics", get(metrics::metrics_handler))
        .merge(openapi::openapi_routes(openapi))
        // Request logging; runs inside the request-id middleware so the
        // header is already populated when the span is created.
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|req: &Request<Body>| {
                    let request_id = req
                        .headers()
                        .get(middleware::REQUEST_ID_HEADER)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("-");
                    tracing::info_span!(
                        "http_request",
                        method = %req.method(),
                        uri = %req.uri().path(),
                        request_id,
                    )
                })
                .on_response(|resp: &Response<Body>, latency: Duration, _span: &Span| {
                    // The request id is recorded on the span at creation time
                    // (the response header is only set further out the stack).
                    info!(
                        status = resp.status().as_u16(),
                        latency_ms = latency.as_millis() as u64,
                        "request completed"
                    );
                }),
        )
        .layer(from_fn(metrics::track_http_metrics))
        .layer(from_fn(middleware::propagate_request_id))
        .with_state(state)
}

/// Security middleware applied to every business API route (versioned and
/// legacy alike). Request order (outermost last): CORS -> rate limit -> auth
/// -> body limit -> timeout -> handler. Auth runs after rate-limit (cheap
/// rejection of floods before token work) and before body-limit (reject bad
/// tokens before reading a body).
fn secure(router: Router<CoreState>, mw: &MiddlewareConfig, state: CoreState) -> Router<CoreState> {
    let limiter = RateLimiter::new(mw.rate_limit_per_second, mw.rate_limit_window);
    let router = router
        .layer(axum::middleware::from_fn_with_state(
            mw.request_timeout,
            middleware::timeout,
        ))
        .layer(RequestBodyLimitLayer::new(mw.body_limit_bytes))
        .layer(axum::middleware::from_fn_with_state(
            state,
            middleware::auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            limiter,
            middleware::rate_limit,
        ));
    match cors_layer(&mw.cors_allowed_origins) {
        Some(cors) => router.layer(cors),
        None => router,
    }
}

/// Build a CORS layer from the configured whitelist. Empty list = CORS
/// disabled entirely (no preflight handling, browsers block cross-origin).
fn cors_layer(origins: &[String]) -> Option<CorsLayer> {
    if origins.is_empty() {
        return None;
    }
    let layer = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static(middleware::REQUEST_ID_HEADER),
        ])
        .expose_headers([HeaderName::from_static(middleware::REQUEST_ID_HEADER)]);
    if origins.iter().any(|o| o == "*") {
        Some(layer.allow_origin(AllowOrigin::any()))
    } else {
        let parsed: Vec<HeaderValue> = origins
            .iter()
            .filter_map(|o| match o.parse::<HeaderValue>() {
                Ok(v) => Some(v),
                Err(err) => {
                    tracing::warn!(origin = %o, error = %err, "ignoring invalid CORS origin");
                    None
                }
            })
            .collect();
        if parsed.is_empty() {
            return None;
        }
        Some(layer.allow_origin(AllowOrigin::list(parsed)))
    }
}

/// Bind, serve with graceful shutdown, then close the pool.
pub async fn serve(
    app: Router,
    bind_addr: &str,
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    info!(addr = %bind_addr, "server listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown::shutdown_signal())
    .await?;

    pool.close().await;
    info!("shutdown complete");
    Ok(())
}
