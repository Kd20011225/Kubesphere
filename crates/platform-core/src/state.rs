//! Shared core state. The pool is internally synchronized and cheap to
//! clone, so no `Mutex` around state is ever needed.

use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

#[derive(Clone)]
pub struct CoreState {
    pub pool: PgPool,
    pub metrics: PrometheusHandle,
}

impl CoreState {
    pub fn new(pool: PgPool, metrics: PrometheusHandle) -> Self {
        Self { pool, metrics }
    }
}
