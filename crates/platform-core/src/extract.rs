//! Request extractors that fold axum's default plain-text rejections into
//! the platform's unified error envelope.

use axum::{
    Json,
    extract::{FromRequest, FromRequestParts, Request, path::Path},
    http::{StatusCode, request::Parts},
};
use platform_common::error::AppError;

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
