//! HTTP middleware stack: request-id propagation, timeout mapping and a
//! fixed-window rate limiter. CORS/body-limit/timeout layers are built in
//! `lib.rs` from tower-http.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, Method, header::HeaderName},
    middleware::Next,
    response::{IntoResponse, Response},
};
use platform_common::{error::AppError, principal::Principal};
use uuid::Uuid;

use crate::{extract::AuthPrincipal, state::CoreState};

/// Header carrying the request/correlation id, end to end.
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// Request id stored in extensions for downstream logging.
#[derive(Debug, Clone)]
pub struct RequestId(pub String);

fn request_id_header(value: &str) -> HeaderValue {
    // `from_str` rejects control characters, so no header injection is possible.
    HeaderValue::from_str(value).unwrap_or_else(|_| HeaderValue::from_static("invalid"))
}

/// Incoming ids are trusted only when short and restricted to a safe alphabet;
/// anything else is replaced by a fresh UUID (never echoed back verbatim).
fn sanitize_incoming(value: &str) -> Option<String> {
    let ok = !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then(|| value.to_string())
}

/// Propagate (or generate) a request id on every request and mirror it onto
/// the response so clients can correlate logs.
pub async fn propagate_request_id(mut req: Request, next: Next) -> Response {
    let id = req
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_incoming)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    req.extensions_mut().insert(RequestId(id.clone()));
    req.headers_mut().insert(
        HeaderName::from_static(REQUEST_ID_HEADER),
        request_id_header(&id),
    );

    let mut resp = next.run(req).await;
    resp.headers_mut().insert(
        HeaderName::from_static(REQUEST_ID_HEADER),
        request_id_header(&id),
    );
    resp
}

/// Request timeout as middleware: expired requests get the unified
/// 503 TIMEOUT envelope instead of a bare connection error.
pub async fn timeout(State(deadline): State<Duration>, req: Request<Body>, next: Next) -> Response {
    match tokio::time::timeout(deadline, next.run(req)).await {
        Ok(resp) => resp,
        Err(_elapsed) => AppError::Timeout.into_response(),
    }
}

/// Fixed-window rate limiter: at most `max_per_window` requests per key per
/// `window`. Keyed by source IP (`ConnectInfo`), falling back to a shared
/// bucket when the connect info is absent (e.g. in-process tests).
///
/// The internal `Mutex` is only ever held for a map lookup/update — never
/// across an `.await` — which keeps this within the platform's locking rules.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    state: Arc<Mutex<HashMap<String, WindowCounter>>>,
    max_per_window: u32,
    window: Duration,
}

#[derive(Debug, Clone, Copy)]
struct WindowCounter {
    window_start_secs: u64,
    count: u32,
}

impl RateLimiter {
    pub fn per_second(max_per_second: u32) -> Self {
        Self::new(max_per_second, Duration::from_secs(1))
    }

    pub fn new(max_per_window: u32, window: Duration) -> Self {
        Self {
            state: Arc::new(Mutex::new(HashMap::new())),
            max_per_window,
            window,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, WindowCounter>> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether this request may proceed. Pure map arithmetic, no `.await`.
    pub fn allow(&self, key: &str, now: SystemTime) -> bool {
        let now_secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let window_secs = self.window.as_secs().max(1);
        let mut map = self.lock();
        // Bound memory: drop all buckets once the map grows past a hard cap.
        if map.len() >= 10_000 {
            map.clear();
        }
        let entry = map.entry(key.to_string()).or_insert(WindowCounter {
            window_start_secs: now_secs,
            count: 0,
        });
        if now_secs.saturating_sub(entry.window_start_secs) >= window_secs {
            entry.window_start_secs = now_secs;
            entry.count = 0;
        }
        if entry.count >= self.max_per_window {
            return false;
        }
        entry.count += 1;
        true
    }
}

/// axum middleware form of [`RateLimiter`].
pub async fn rate_limit(
    State(limiter): State<RateLimiter>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let key = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    if limiter.allow(&key, SystemTime::now()) {
        next.run(req).await
    } else {
        AppError::RateLimited.into_response()
    }
}

/// Paths that never require authentication: health probes, the auth endpoints
/// themselves (login/callback/breakglass), OpenAPI docs and metrics.
fn is_public_path(method: &Method, path: &str) -> bool {
    matches!(
        path,
        "/livez" | "/readyz" | "/metrics" | "/api-docs/openapi.json"
    ) || path.starts_with("/api/v1/auth/login")
        || path.starts_with("/api/v1/auth/callback")
        || path.starts_with("/api/v1/auth/breakglass")
        // OIDC discovery helper
        || path.starts_with("/api/v1/auth/issuer")
        // Static console assets (the SPA login page must load unauthenticated)
        || (!path.starts_with("/api/") && method == Method::GET)
}

/// Authentication middleware (ADR 0005: auth as middleware, not in handlers).
///
/// Extracts the Bearer token from the `Authorization` header, validates it via
/// the configured [`IdentityProvider`], checks revocation via [`SessionStore`],
/// and inserts an [`AuthPrincipal`] into request extensions. Handlers opt into
/// requiring it via the `AuthPrincipal` extractor.
///
/// When `state.auth_required` is false (default during the M2 rollout), a
/// missing/invalid token is allowed through with no principal attached — so the
/// platform keeps serving the M1 surface until every route is protected.
pub async fn auth(State(state): State<CoreState>, mut req: Request, next: Next) -> Response {
    if is_public_path(req.method(), req.uri().path()) {
        return next.run(req).await;
    }

    // Extract the bearer token (Authorization: Bearer <jwt>).
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").map(str::to_string));

    let Some(token) = token else {
        if state.auth_required {
            return AppError::Unauthorized("missing bearer token".into()).into_response();
        }
        return next.run(req).await;
    };

    match state.identity.validate_token(&token).await {
        Ok(principal) => {
            // Revocation check (fail closed: a revoked token is rejected even
            // when auth is optional).
            if let Some(jti) = principal.jti()
                && state.session.is_revoked(jti).await
            {
                return AppError::Unauthorized("session revoked".into()).into_response();
            }
            req.extensions_mut()
                .insert(AuthPrincipal(Arc::new(principal)));
            next.run(req).await
        }
        Err(err) => {
            if state.auth_required {
                err.into_response()
            } else {
                // Auth optional + bad token: pass through anonymous.
                next.run(req).await
            }
        }
    }
}

#[allow(dead_code)]
fn _ensure_principal_used(_p: &Principal) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_accepts_safe_ids() {
        assert_eq!(
            sanitize_incoming("req-001_ABC.x"),
            Some("req-001_ABC.x".to_string())
        );
    }

    #[test]
    fn sanitizer_rejects_unsafe_ids() {
        assert_eq!(sanitize_incoming(""), None);
        assert_eq!(sanitize_incoming("bad\r\nid"), None);
        assert_eq!(sanitize_incoming(&"x".repeat(129)), None);
    }

    #[test]
    fn limiter_enforces_window() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert!(limiter.allow("a", t0));
        assert!(limiter.allow("a", t0));
        assert!(!limiter.allow("a", t0));
        // A different key has its own bucket.
        assert!(limiter.allow("b", t0));
        // After the window elapses the bucket resets.
        let t1 = t0 + Duration::from_secs(61);
        assert!(limiter.allow("a", t1));
    }
}
