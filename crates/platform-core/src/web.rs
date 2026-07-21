//! Static console hosting. The API owns every `/api`, `/livez`, `/readyz`,
//! `/metrics` and `/api-docs` path; all other GET requests fall through to
//! the single-page console in `WEB_ROOT` (with `index.html` as the SPA
//! fallback). When `WEB_ROOT` is unset the binary serves no static content
//! at all — the console is optional packaging, not a runtime requirement.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
    response::Response,
};
use tower::Service as _;
use tower_http::services::{ServeDir, ServeFile};

/// Paths that must never be answered by the static fallback, even for GET.
const API_PREFIXES: [&str; 5] = ["/api/", "/api-docs", "/livez", "/readyz", "/metrics"];

/// Mount the console under `/`, guarding API prefixes with a JSON 404.
pub fn mount_console(app: Router, root: &str) -> Router {
    let index = format!("{root}/index.html");
    let static_files = ServeDir::new(root).fallback(ServeFile::new(index));
    app.fallback_service(tower::service_fn(move |req: Request<Body>| {
        let path = req.uri().path().to_string();
        let is_api = API_PREFIXES.iter().any(|p| path.starts_with(p));
        let mut files = static_files.clone();
        async move {
            if is_api {
                let body = serde_json::json!({
                    "code": "NOT_FOUND",
                    "message": "no such API route",
                });
                return Ok::<_, std::convert::Infallible>(
                    Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body.to_string()))
                        .expect("404 response"),
                );
            }
            files
                .call(req)
                .await
                .map(|r| r.map(Body::new))
                .map_err(|never| match never {})
        }
    }))
}
