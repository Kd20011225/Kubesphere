//! Auth routes: OIDC login/callback, break-glass, logout, /me.
//!
//! Authentication resolves an external/local credential into a platform
//! `Principal`; the platform then issues its own short-lived JWT (jwt.rs) which
//! the SPA carries as a Bearer token (L7 adds the secure-cookie + CSRF path).

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use platform_common::{
    auth::SessionStore as _,
    error::AppError,
    principal::{IdentitySource, Principal},
};
use platform_core::{
    CoreState,
    extract::{AuthPrincipal, MaybePrincipal},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    domain::IdentitySource as DbIdentitySource,
    jwt::JwtAuthority,
    oidc::{self, OidcClient},
    repository,
    service::provider::PgSessionStore,
};

/// Bundles everything the auth routes need. Constructed once at startup, then
/// stored in CoreState behind `Arc<dyn Any>` and downcast by the handlers.
#[derive(Clone)]
pub struct AuthService {
    pub oidc: Option<OidcClient>,
    pub authority: Arc<JwtAuthority>,
    pub session: Arc<PgSessionStore>,
    /// Per-process HMAC key for the signed state cookie (L7: configured).
    pub state_secret: Arc<[u8; 32]>,
    /// Redirect target after successful OIDC login (the SPA origin).
    pub ui_origin: String,
    pub breakglass_enabled: bool,
}

/// Downcast the CoreState's auth service, or 500 if not wired. AuthService is
/// cheap to clone (all fields are Arc/handles).
fn auth_service(state: &CoreState) -> Result<AuthService, AppError> {
    state
        .auth_service
        .as_ref()
        .and_then(|a| a.downcast_ref::<AuthService>().cloned())
        .ok_or_else(|| AppError::Internal("auth service not configured".into()))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LoginResponse {
    /// When OIDC is configured, the URL the browser should redirect to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    pub oidc_enabled: bool,
    pub breakglass_enabled: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BreakGlassRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub principal: PrincipalSummary,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PrincipalSummary {
    pub user_id: String,
    pub subject: String,
    pub display_name: String,
    pub source: IdentitySource,
    pub groups: Vec<String>,
}

impl From<&Principal> for PrincipalSummary {
    fn from(p: &Principal) -> Self {
        Self {
            user_id: p.user_id.to_string(),
            subject: p.subject.clone(),
            display_name: p.display_name.clone(),
            source: p.source,
            groups: p.groups.clone(),
        }
    }
}

impl From<&AuthPrincipal> for PrincipalSummary {
    fn from(p: &AuthPrincipal) -> Self {
        PrincipalSummary::from(&**p)
    }
}

pub fn routes() -> Router<CoreState> {
    Router::new()
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/breakglass", post(breakglass))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
}

/// `GET /auth/login` — returns the OIDC authorization URL (or signals that
/// only break-glass is available).
#[utoipa::path(
    get,
    path = "/api/v1/auth/login",
    responses((status = 200, description = "Login options + OIDC authorization URL", body = LoginResponse)),
    tag = "identity"
)]
pub async fn login(State(state): State<CoreState>) -> Result<Json<LoginResponse>, AppError> {
    let auth = auth_service(&state)?;
    let oidc_enabled = auth.oidc.is_some();
    let authorization_url = if let Some(oidc) = &auth.oidc {
        let req = oidc.authorization_url(&[]);
        let signed = oidc::sign_state(
            auth.state_secret.as_ref(),
            &req.state,
            &req.pkce_verifier,
            req.nonce.secret(),
        );
        // The signed state travels back via a query param the SPA appends to
        // the callback (L7 moves this to an HttpOnly cookie).
        Some(format!(
            "{}&state_cookie={}",
            req.url,
            percent_encode(&signed)
        ))
    } else {
        None
    };
    Ok(Json(LoginResponse {
        authorization_url,
        oidc_enabled,
        breakglass_enabled: auth.breakglass_enabled,
    }))
}

/// `GET /auth/callback?code=...&state=...&state_cookie=...` — OIDC code
/// exchange. JIT-provisions the user, issues a platform JWT.
#[utoipa::path(
    get,
    path = "/api/v1/auth/callback",
    params(("code" = String, Query), ("state" = String, Query)),
    responses(
        (status = 302, description = "Redirect to the SPA with token (fragment)"),
        (status = 401, description = "OIDC exchange failed", body = platform_common::error::ErrorBody),
    ),
    tag = "identity"
)]
pub async fn callback(
    State(state): State<CoreState>,
    Query(q): Query<CallbackWithCookie>,
) -> Result<Response, AppError> {
    let auth = auth_service(&state)?;
    let oidc = auth
        .oidc
        .as_ref()
        .ok_or_else(|| AppError::Unauthorized("OIDC not configured".into()))?;
    let (expected_state, verifier, nonce_str) =
        oidc::verify_state(auth.state_secret.as_ref(), &q.state_cookie)
            .ok_or_else(|| AppError::Unauthorized("invalid or expired state cookie".into()))?;
    if expected_state != q.state {
        return Err(AppError::Unauthorized("state mismatch (CSRF)".into()));
    }
    let nonce = openidconnect::Nonce::new(nonce_str);
    let tokens = oidc.exchange_code(&q.code, &verifier, &nonce).await?;

    // JIT-provision: create the user row on first sight of this OIDC sub.
    let user = match repository::find_user_by_subject(&state.pool, &tokens.subject).await {
        Ok(Some(u)) => u,
        Ok(None) => {
            let id = uuid::Uuid::new_v4();
            repository::insert_user(
                &state.pool,
                id,
                &tokens.subject,
                &tokens.display_name,
                tokens.email.as_deref(),
                DbIdentitySource::Oidc,
                None,
            )
            .await
            .map_err(|e| AppError::Internal(format!("JIT user provision failed: {e}")))?
        }
        Err(e) => return Err(AppError::Internal(format!("user lookup failed: {e}"))),
    };
    if !user.is_active {
        return Err(AppError::Unauthorized("user disabled".into()));
    }

    let principal = Principal {
        user_id: user.id,
        subject: user.subject,
        display_name: user.display_name,
        email: user.email,
        source: IdentitySource::Oidc,
        groups: vec![],
        tenant_scope: None,
        jti: None,
    };
    issue_token_redirect(&auth, &principal)
}

/// `POST /auth/breakglass` — local argon2 login (when enabled).
#[utoipa::path(
    post,
    path = "/api/v1/auth/breakglass",
    request_body = BreakGlassRequest,
    responses(
        (status = 200, description = "Platform access token", body = TokenResponse),
        (status = 401, description = "Break-glass disabled or bad credentials", body = platform_common::error::ErrorBody),
    ),
    tag = "identity"
)]
pub async fn breakglass(
    State(state): State<CoreState>,
    Json(body): Json<BreakGlassRequest>,
) -> Result<Json<TokenResponse>, AppError> {
    let principal = state
        .identity
        .resolve_breakglass(&body.username, &body.password)
        .await?;
    let auth = auth_service(&state)?;
    issue_token(&auth, &principal)
}

/// `POST /auth/logout` — revoke the current session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    responses((status = 204, description = "Session revoked")),
    tag = "identity"
)]
pub async fn logout(
    State(state): State<CoreState>,
    MaybePrincipal(principal): MaybePrincipal,
) -> Result<StatusCode, AppError> {
    let auth = auth_service(&state)?;
    if let Some(p) = principal
        && let Some(jti) = p.jti()
    {
        auth.session.revoke(jti).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /auth/me` — the current principal (for the SPA).
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    responses(
        (status = 200, description = "Current principal", body = PrincipalSummary),
        (status = 401, description = "Not authenticated", body = platform_common::error::ErrorBody),
    ),
    tag = "identity"
)]
pub async fn me(
    MaybePrincipal(principal): MaybePrincipal,
) -> Result<Json<PrincipalSummary>, AppError> {
    let p = principal.ok_or_else(|| AppError::Unauthorized("not authenticated".into()))?;
    Ok(Json(PrincipalSummary::from(&*p)))
}

#[derive(Debug, Deserialize)]
pub struct CallbackWithCookie {
    pub code: String,
    pub state: String,
    pub state_cookie: String,
}

fn issue_token(auth: &AuthService, principal: &Principal) -> Result<Json<TokenResponse>, AppError> {
    let (token, _exp) = auth.authority.issue(principal)?;
    Ok(Json(TokenResponse {
        access_token: token,
        token_type: "Bearer",
        expires_in: crate::jwt::ACCESS_TOKEN_TTL,
        principal: PrincipalSummary::from(principal),
    }))
}

fn issue_token_redirect(auth: &AuthService, principal: &Principal) -> Result<Response, AppError> {
    let (token, _exp) = auth.authority.issue(principal)?;
    // Redirect to the SPA with the token in the URL fragment (never the
    // querystring, so it stays out of server logs / referer headers).
    let target = format!(
        "{}/#/auth/callback?access_token={}",
        auth.ui_origin.trim_end_matches('/'),
        percent_encode(&token)
    );
    Ok(Redirect::temporary(&target).into_response())
}

/// Minimal percent-encoding for the chars that appear in JWTs / signed state,
/// safe for a URL query value.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
