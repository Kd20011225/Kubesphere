//! `platform-common`: shared contracts for the platform and every extension.
//!
//! - [`error`]: the single error type + JSON envelope.
//! - [`config`]: environment-driven runtime configuration.
//! - [`pagination`]: uniform list query/response shapes.
//! - [`meta`]: uniform resource metadata + time format (RFC 3339 UTC).
//! - [`idempotency`]: idempotent-create semantics shared by extensions.

pub mod config;
pub mod error;
pub mod idempotency;
pub mod meta;
pub mod pagination;
