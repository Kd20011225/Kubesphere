//! HTTP layer: parses requests, delegates to services, converts responses.
//! No business rules and no hand-written error responses live here.

pub mod cluster;
pub mod reservation;
