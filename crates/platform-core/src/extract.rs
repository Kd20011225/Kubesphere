//! Request extractors that fold axum's default plain-text rejections into
//! the platform's unified error envelope.

use axum::{
    Json,
    extract::{FromRequest, FromRequestParts, Request, path::Path},
    http::{StatusCode, request::Parts},
};
use platform_common::{error::AppError, principal::Principal};
use std::sync::Arc;

/// JSON body extractor that maps malformed payloads into the unified
/// `AppError::Validation` envelope instead of axum's default plain-text 400.
/// Oversized bodies keep their 413 semantics (`PAYLOAD_TOO_LARGE`).
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    Json<T>: FromRequest<S, Rejection = axum::extract::rejection::JsonRejection>,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(req, state)
            .await
            .map_err(|rejection| {
                if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    AppError::PayloadTooLarge
                } else {
                    AppError::Validation(format!("invalid request body: {}", rejection.body_text()))
                }
            })?;
        Ok(Self(value))
    }
}

/// Path extractor with the same unified-error behaviour.
pub struct ApiPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    S: Send + Sync,
    Path<T>: FromRequestParts<S, Rejection = axum::extract::rejection::PathRejection>,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(value) =
            Path::<T>::from_request_parts(parts, state)
                .await
                .map_err(|rejection| {
                    AppError::Validation(format!(
                        "invalid path parameter: {}",
                        rejection.body_text()
                    ))
                })?;
        Ok(Self(value))
    }
}

/// The authenticated principal for the current request.
///
/// Inserted into request extensions by the auth middleware
/// (`platform_core::middleware::auth`). Handlers add `principal: AuthPrincipal`
/// to their signature to require authentication; when `auth_required` is false
/// and no token was presented, a handler that asks for it still gets 401 — so
/// individual handlers can opt into requiring auth even before the global
/// switch flips.
#[derive(Debug, Clone)]
pub struct AuthPrincipal(pub Arc<Principal>);

impl<S> FromRequestParts<S> for AuthPrincipal
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthPrincipal>()
            .cloned()
            .ok_or(AppError::Unauthorized("authentication required".into()))
    }
}

impl std::ops::Deref for AuthPrincipal {
    type Target = Principal;
    fn deref(&self) -> &Principal {
        &self.0
    }
}

/// The principal for the current request, or `None` when unauthenticated.
///
/// Unlike `Option<AuthPrincipal>` (whose axum `Handler` bound is finicky),
/// this is a first-class extractor handlers use for endpoints that behave
/// differently for anonymous vs. authenticated callers (e.g. `/auth/me`).
#[derive(Debug, Clone)]
pub struct MaybePrincipal(pub Option<Arc<Principal>>);

impl<S> FromRequestParts<S> for MaybePrincipal
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(MaybePrincipal(
            parts.extensions.get::<AuthPrincipal>().map(|p| p.0.clone()),
        ))
    }
}
