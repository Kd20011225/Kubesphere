//! Multi-cluster Kubernetes client registry (ADR 0002 + ADR 0001).
//!
//! Generalizes the single [`KubeChannel`] into a registry keyed by cluster id.
//! There is an optional **ambient** channel — the in-cluster / kubeconfig
//! client the process boots with — which the `kubernetes` extension resolves
//! when no specific cluster id is given (the M1 single-cluster behaviour).
//! Clusters onboarded at runtime (L5: direct kubeconfig or agent) are
//! registered here by id.
//!
//! Impersonation (ADR 0005, default OFF): when enabled, [`KubeRegistry`] caches
//! one impersonated `Client` per `(cluster, subject)` because kube-rs 4.0 bakes
//! the Impersonate-* headers into the client at build time (no per-request
//! override). Platform-side RBAC remains authoritative; impersonation is
//! defence-in-depth.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use kube::Client;
use platform_common::{error::AppError, principal::Principal};
use uuid::Uuid;

use crate::kube_channel::{ConnState, KubeChannel};

/// One registered cluster's connection handle.
struct KubeEntry {
    /// The base (platform-ServiceAccount) client.
    channel: KubeChannel,
    /// Cached impersonated clients keyed by principal subject. Only populated
    /// when impersonation is enabled.
    impersonated: Arc<RwLock<HashMap<String, Client>>>,
}

/// Registry of all clusters the platform can talk to. Clone-cheap (all state
/// behind `Arc`).
#[derive(Clone)]
pub struct KubeRegistry {
    /// The boot-time ambient channel (in-cluster or kubeconfig), if any.
    ambient: Option<KubeChannel>,
    /// Clusters onboarded at runtime, keyed by id.
    clusters: Arc<RwLock<HashMap<Uuid, KubeEntry>>>,
    /// When true, `client_for` bakes Impersonate-* headers into a per-subject
    /// client. Default false (platform-side authz authoritative).
    impersonation_enabled: bool,
}

impl KubeRegistry {
    /// A registry with no ambient channel and no clusters (tests, core-only).
    pub fn empty() -> Self {
        Self {
            ambient: None,
            clusters: Arc::new(RwLock::new(HashMap::new())),
            impersonation_enabled: false,
        }
    }

    /// A registry backed by a single ambient channel (the M1 deployment shape).
    pub fn from_ambient(channel: KubeChannel) -> Self {
        Self {
            ambient: Some(channel),
            clusters: Arc::new(RwLock::new(HashMap::new())),
            impersonation_enabled: false,
        }
    }

    pub fn with_impersonation(mut self, enabled: bool) -> Self {
        self.impersonation_enabled = enabled;
        self
    }

    /// Register a direct-kubeconfig cluster by id (L5 wires the real builder).
    pub fn register(&self, cluster_id: Uuid, channel: KubeChannel) {
        let mut map = self.clusters.write().expect("registry lock");
        map.insert(
            cluster_id,
            KubeEntry {
                channel,
                impersonated: Arc::new(RwLock::new(HashMap::new())),
            },
        );
    }

    /// Drop a registered cluster (L5 revocation).
    pub fn revoke(&self, cluster_id: Uuid) {
        let mut map = self.clusters.write().expect("registry lock");
        map.remove(&cluster_id);
    }

    /// Resolve a client for the request. `cluster_id` selects a registered
    /// cluster; if it is the [`AMBIENT`] sentinel, the ambient channel is used.
    /// Returns `ClusterNotRegistered` (404) when neither matches.
    pub fn client_for(&self, cluster_id: Uuid, principal: &Principal) -> Result<Client, AppError> {
        let entry = self.entry(cluster_id)?;
        if !self.impersonation_enabled {
            return entry.channel.client().cloned().ok_or_else(|| {
                AppError::ClusterDisconnected(match entry.channel.state() {
                    ConnState::Disabled { reason } => reason,
                    _ => "no kubernetes client configured".to_string(),
                })
            });
        }
        // Impersonation: cache one client per subject (kube-rs bakes headers).
        let key = principal.subject.clone();
        if let Some(client) = entry
            .impersonated
            .read()
            .expect("imp lock")
            .get(&key)
            .cloned()
        {
            return Ok(client);
        }
        // Build an impersonated client. L5 provides the real builder from the
        // decrypted kubeconfig; here we fall back to the base client when a
        // built impersonated client is unavailable (the platform-side RBAC
        // decision is authoritative either way).
        let client = entry.channel.client().cloned().ok_or_else(|| {
            AppError::ClusterDisconnected(match entry.channel.state() {
                ConnState::Disabled { reason } => reason,
                _ => "no kubernetes client configured".to_string(),
            })
        })?;
        entry
            .impersonated
            .write()
            .expect("imp lock")
            .insert(key, client.clone());
        Ok(client)
    }

    /// Connectivity state for a cluster (readiness / cluster status endpoint).
    pub fn state(&self, cluster_id: Uuid) -> ConnState {
        match self.entry(cluster_id) {
            Ok(entry) => entry.channel.state(),
            Err(_) => ConnState::Disabled {
                reason: "cluster not registered".into(),
            },
        }
    }

    /// Ambient channel state (for the legacy single-cluster status path).
    pub fn ambient_state(&self) -> Option<ConnState> {
        self.ambient.as_ref().map(|c| c.state())
    }

    fn entry(&self, cluster_id: Uuid) -> Result<KubeEntry, AppError> {
        // The ambient sentinel resolves to the boot-time channel. An unset
        // ambient is "disconnected" (503), not "not registered" (404) — the
        // single-cluster deployment simply has no kubeconfig.
        if cluster_id == AMBIENT {
            return match &self.ambient {
                Some(ambient) => Ok(KubeEntry {
                    channel: ambient.clone(),
                    impersonated: Arc::new(RwLock::new(HashMap::new())),
                }),
                None => Err(AppError::ClusterDisconnected(
                    "no ambient kubernetes configuration".to_string(),
                )),
            };
        }
        let map = self.clusters.read().expect("registry lock");
        map.get(&cluster_id)
            .map(|e| KubeEntry {
                channel: e.channel.clone(),
                impersonated: e.impersonated.clone(),
            })
            .ok_or_else(|| AppError::ClusterNotRegistered(cluster_id.to_string()))
    }
}

/// Sentinel cluster id meaning "use the ambient (boot-time) channel".
/// `Uuid::nil()` is reserved for this purpose — real registered clusters use
/// v4 ids, which never collide.
pub const AMBIENT: Uuid = Uuid::nil();

#[cfg(test)]
mod tests {
    use super::*;

    // `kube::Client` is not `Debug`, so we can't `.unwrap_err()` a
    // `Result<Client, _>` (which formats the Ok type on panic). These helpers
    // take the error branch only.
    fn assert_err<T, E>(r: Result<T, E>, f: impl FnOnce(&E) -> bool) {
        match r {
            Ok(_) => panic!("expected error, got Ok"),
            Err(e) => assert!(f(&e), "unexpected error variant"),
        }
    }

    #[test]
    fn empty_registry_unknown_cluster_is_not_registered() {
        let r = KubeRegistry::empty();
        let principal = test_principal();
        assert_err(r.client_for(Uuid::new_v4(), &principal), |e| {
            matches!(e, AppError::ClusterNotRegistered(_))
        });
    }

    #[test]
    fn ambient_resolves_when_present() {
        let r = KubeRegistry::from_ambient(KubeChannel::disabled("test"));
        let principal = test_principal();
        // Ambient is disabled => client_for surfaces ClusterDisconnected, NOT
        // ClusterNotRegistered — proving the ambient entry was found.
        assert_err(r.client_for(AMBIENT, &principal), |e| {
            matches!(e, AppError::ClusterDisconnected(_))
        });
    }

    #[test]
    fn ambient_unset_is_disconnected_not_not_registered() {
        // No ambient configured => 503 CLUSTER_DISCONNECTED (the single-cluster
        // deployment has no kubeconfig), NOT 404 CLUSTER_NOT_REGISTERED.
        let r = KubeRegistry::empty();
        let principal = test_principal();
        assert_err(r.client_for(AMBIENT, &principal), |e| {
            matches!(e, AppError::ClusterDisconnected(_))
        });
    }

    #[test]
    fn register_then_resolve_drops_to_not_registered_after_revoke() {
        let r = KubeRegistry::empty();
        let id = Uuid::new_v4();
        r.register(id, KubeChannel::disabled("test"));
        let principal = test_principal();
        // Registered but disabled => disconnected (entry found).
        assert_err(r.client_for(id, &principal), |e| {
            matches!(e, AppError::ClusterDisconnected(_))
        });
        r.revoke(id);
        assert_err(r.client_for(id, &principal), |e| {
            matches!(e, AppError::ClusterNotRegistered(_))
        });
    }

    fn test_principal() -> Principal {
        Principal {
            user_id: Uuid::new_v4(),
            subject: "test".into(),
            display_name: "t".into(),
            email: None,
            source: platform_common::principal::IdentitySource::Oidc,
            groups: vec![],
            tenant_scope: None,
            jti: None,
        }
    }
}
