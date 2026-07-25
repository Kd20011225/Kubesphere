//! Shared core state. The pool is internally synchronized and cheap to
//! clone, so no `Mutex` around state is ever needed.

use std::sync::Arc;

use metrics_exporter_prometheus::PrometheusHandle;
use platform_common::auth::{
    AuthzDecider, DenyAllProvider, IdentityProvider, NoopSessionStore, SessionStore,
};
use sqlx::PgPool;

use crate::{kube_channel::KubeChannel, kube_registry::KubeRegistry};

#[derive(Clone)]
pub struct CoreState {
    pub pool: PgPool,
    pub metrics: PrometheusHandle,
    /// Multi-cluster Kubernetes registry (ADR 0002 + ADR 0001). Holds the
    /// boot-time ambient channel plus clusters onboarded at runtime. Disabled
    /// (empty) in core-only tests and deployments without a cluster.
    pub kube: KubeRegistry,
    /// Whether Kubernetes write operations are allowed (default: false —
    /// read-only until end-user authentication lands, ADR 0005).
    pub kube_writes_enabled: bool,
    /// Identity provider (OIDC / break-glass). Defaults to DenyAllProvider so
    /// core-only builds/tests run without a DB-backed identity crate.
    pub identity: Arc<dyn IdentityProvider>,
    /// Session revocation store. Defaults to NoopSessionStore.
    pub session: Arc<dyn SessionStore>,
    /// Platform-side RBAC decider. Defaults to DenyAllProvider.
    pub authz: Arc<dyn AuthzDecider>,
    /// When false (default during the M2 rollout), authentication is not yet
    /// enforced — the auth middleware inserts an anonymous-ish principal only
    /// when a token is present. Flipped to true once all routes are protected.
    pub auth_required: bool,
    /// Identity auth-route service (the identity crate's `AuthService`),
    /// stored as `Any` so core need not depend on the identity crate (ADR
    /// 0002). Set by the binary; `None` in core-only builds. The identity
    /// handlers downcast it.
    pub auth_service: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl CoreState {
    pub fn new(pool: PgPool, metrics: PrometheusHandle) -> Self {
        Self {
            pool,
            metrics,
            kube: KubeRegistry::empty(),
            kube_writes_enabled: false,
            identity: Arc::new(DenyAllProvider),
            session: Arc::new(NoopSessionStore),
            authz: Arc::new(DenyAllProvider),
            auth_required: false,
            auth_service: None,
        }
    }

    /// Wrap a single ambient (boot-time) channel into the registry — the M1
    /// deployment shape, where the platform manages one in-cluster/kubeconfig
    /// cluster.
    pub fn with_kube(mut self, kube: KubeChannel) -> Self {
        self.kube = KubeRegistry::from_ambient(kube);
        self
    }

    /// Set the registry directly (advanced: tests that register multiple
    /// clusters).
    pub fn with_kube_registry(mut self, registry: KubeRegistry) -> Self {
        self.kube = registry;
        self
    }

    pub fn with_kube_writes(mut self, enabled: bool) -> Self {
        self.kube_writes_enabled = enabled;
        self
    }

    pub fn with_identity(mut self, identity: Arc<dyn IdentityProvider>) -> Self {
        self.identity = identity;
        self
    }

    pub fn with_session(mut self, session: Arc<dyn SessionStore>) -> Self {
        self.session = session;
        self
    }

    pub fn with_authz(mut self, authz: Arc<dyn AuthzDecider>) -> Self {
        self.authz = authz;
        self
    }

    pub fn with_auth_required(mut self, required: bool) -> Self {
        self.auth_required = required;
        self
    }

    pub fn with_auth_service(mut self, svc: Arc<dyn std::any::Any + Send + Sync>) -> Self {
        self.auth_service = Some(svc);
        self
    }
}
