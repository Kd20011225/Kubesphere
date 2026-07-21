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
    /// Whether Kubernetes write operations are allowed (default: false —
    /// read-only until end-user authentication lands, ADR 0005).
    pub kube_writes_enabled: bool,
}

impl CoreState {
    pub fn new(pool: PgPool, metrics: PrometheusHandle) -> Self {
        Self {
            pool,
            metrics,
            kube: KubeChannel::disabled("not configured"),
            kube_writes_enabled: false,
        }
    }

    pub fn with_kube(mut self, kube: KubeChannel) -> Self {
        self.kube = kube;
        self
    }

    pub fn with_kube_writes(mut self, enabled: bool) -> Self {
        self.kube_writes_enabled = enabled;
        self
    }
}
