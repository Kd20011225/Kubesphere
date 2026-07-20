//! Idempotent-create semantics (ADR 0004), shared by all extensions.
//!
//! A creation request carries a client-chosen idempotency key. Retries with
//! the *same* payload must return the originally created resource; retries
//! with a *different* payload under the same key are a client bug and must
//! fail with `409 IDEMPOTENCY_CONFLICT`.

use crate::error::AppError;

/// Outcome of an idempotent create attempt.
#[derive(Debug)]
pub enum Idempotent<T> {
    /// This request won the race and created the resource (side effects done).
    Created(T),
    /// The key already existed with an identical payload; no side effects.
    Replayed(T),
}

impl<T> Idempotent<T> {
    pub fn into_inner(self) -> T {
        match self {
            Self::Created(v) | Self::Replayed(v) => v,
        }
    }

    pub const fn is_replayed(&self) -> bool {
        matches!(self, Self::Replayed(_))
    }
}

/// Resolve a conflict on an idempotency key.
///
/// - `matches_payload == true`  -> idempotent replay of the same request.
/// - `matches_payload == false` -> key reuse with a different payload -> 409.
pub fn resolve_replay<T>(
    existing: T,
    matches_payload: bool,
    request_id: &str,
) -> Result<Idempotent<T>, AppError> {
    if matches_payload {
        Ok(Idempotent::Replayed(existing))
    } else {
        Err(AppError::IdempotencyConflict {
            request_id: request_id.to_string(),
        })
    }
}

/// Standardized OpenAPI description snippet for idempotency semantics.
pub fn semantics_doc() -> &'static str {
    "Idempotent create: retrying with the same idempotency key and an \
     identical payload returns the original resource exactly once; reusing \
     the key with a different payload returns 409 IDEMPOTENCY_CONFLICT."
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[derive(Debug)]
    struct Dummy(i32);

    #[test]
    fn same_payload_replays() {
        let out = resolve_replay(Dummy(1), true, "req-1").expect("replay ok");
        assert!(out.is_replayed());
        assert_eq!(out.into_inner().0, 1);
    }

    #[test]
    fn different_payload_conflicts() {
        let err = resolve_replay(Dummy(1), false, "req-1").expect_err("must conflict");
        assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");
        assert_eq!(err.status(), StatusCode::CONFLICT);
    }
}
