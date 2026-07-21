//! Shared core state. The pool is internally synchronized and cheap to
//! clone, so no `Mutex` around state is ever needed.

use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use crate::kube_channel::KubeChannel;

#[derive(Clone)]
pub struct CoreState {
    pub pool: PgPool,
    pub metrics: PrometheusHandle,
    /// Channel to the Kubernetes API server (ADR 0002). Disabled in
    /// core-only tests and deployments without a cluster.
    pub kube: KubeChannel,
}

impl CoreState {
    pub fn new(pool: PgPool, metrics: PrometheusHandle) -> Self {
        Self {
            pool,
            metrics,
            kube: KubeChannel::disabled("not configured"),
        }
    }

    pub fn with_kube(mut self, kube: KubeChannel) -> Self {
        self.kube = kube;
        self
    }
}
