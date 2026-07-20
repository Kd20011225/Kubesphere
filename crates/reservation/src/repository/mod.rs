//! Data access layer. Every function takes an `PgExecutor`, so callers decide
//! whether a statement runs on the pool directly or inside a transaction.

pub mod cluster;
pub mod reservation;
