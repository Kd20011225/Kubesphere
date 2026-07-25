//! SQL repository for the identity crate. Every function is generic over
//! `PgExecutor` so callers choose pool-vs-transaction (reservation pattern).

pub mod rbac;
pub mod user;

pub use rbac::*;
pub use user::*;
