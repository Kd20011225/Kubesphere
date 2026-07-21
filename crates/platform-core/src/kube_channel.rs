//! The platform's channel to the Kubernetes API server (ADR 0002: core owns
//! the access channel; extensions consume it).
//!
//! Connection sources, in priority order:
//! 1. in-cluster ServiceAccount (`KUBERNETES_SERVICE_HOST`, token + CA files);
//! 2. kubeconfig (`KUBECONFIG` env or `~/.kube/config`).
//!
//! Credentials are handled entirely inside `kube`: only the *source* of the
//! configuration is ever logged, never its content.
//!
//! A background monitor watches a lightweight cluster-scoped resource
//! (namespaces) through `kube::runtime::watcher`, which transparently handles
//! re-list on resourceVersion expiry (410 Gone), reconnect and error backoff.
//! The monitor flips the connectivity state used by readiness reporting and
//! by the error mapping layer. The watch stream is used **only** to track
//! connectivity — no Kubernetes objects are cached or persisted (ADR 0003).

use std::sync::{Arc, RwLock};

use kube::{Api, Client, Config};
use serde::Serialize;
use tracing::{info, warn};
use utoipa::ToSchema;

/// Connectivity state of the API-server channel.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnState {
    /// No usable configuration was found at startup; every Kubernetes
    /// endpoint will answer 503 CLUSTER_DISCONNECTED.
    Disabled {
        reason: String,
    },
    Connecting,
    Connected {
        version: String,
        platform: String,
    },
    Disconnected {
        reason: String,
    },
}

/// Shared handle to the Kubernetes API server. Cheap to clone.
#[derive(Clone)]
pub struct KubeChannel {
    client: Option<Client>,
    state: Arc<RwLock<ConnState>>,
}

impl KubeChannel {
    /// A channel that never connects (unit tests, core-only deployments).
    pub fn disabled(reason: impl Into<String>) -> Self {
        Self {
            client: None,
            state: Arc::new(RwLock::new(ConnState::Disabled {
                reason: reason.into(),
            })),
        }
    }

    /// Try in-cluster config first, then the development kubeconfig.
    ///
    /// This only *builds* the client (no I/O). The monitor task performs the
    /// first real call and flips the state to `Connected`/`Disconnected`.
    pub async fn connect() -> Self {
        let state = Arc::new(RwLock::new(ConnState::Connecting));
        let source = match Config::incluster() {
            Ok(cfg) => Some(("in-cluster service account", cfg)),
            Err(_) => match Config::infer().await {
                Ok(cfg) => Some(("kubeconfig (KUBECONFIG / ~/.kube/config)", cfg)),
                Err(err) => {
                    warn!(error = %err, "no kubernetes configuration found");
                    *state.write().expect("state lock") = ConnState::Disabled {
                        reason: "no in-cluster config and no kubeconfig".to_string(),
                    };
                    None
                }
            },
        };

        let Some((source, config)) = source else {
            return Self {
                client: None,
                state,
            };
        };

        match Client::try_from(config) {
            Ok(client) => {
                info!(source, "kubernetes client configured");
                Self {
                    client: Some(client),
                    state,
                }
            }
            Err(err) => {
                warn!(error = %err, "failed to build kubernetes client");
                *state.write().expect("state lock") = ConnState::Disabled {
                    reason: "invalid kubernetes configuration".to_string(),
                };
                Self {
                    client: None,
                    state,
                }
            }
        }
    }

    /// The connected client, if the channel was configured.
    pub fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    pub fn state(&self) -> ConnState {
        self.state.read().expect("state lock").clone()
    }

    fn set_state(&self, next: ConnState) {
        let mut guard = self.state.write().expect("state lock");
        if std::mem::discriminant(&*guard) != std::mem::discriminant(&next) {
            info!(state = ?next, "kubernetes connectivity changed");
        }
        *guard = next;
    }

    /// Spawn the connectivity monitor. Runs until the process exits; the
    /// runtime's own shutdown drops the task.
    ///
    /// `kube::runtime::watcher` already relists on resourceVersion expiry and
    /// applies error backoff between retries; the outer loop re-creates the
    /// stream if it ever terminates, so the channel survives arbitrarily long
    /// API-server outages.
    pub fn spawn_monitor(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let channel = self.clone();
        tokio::spawn(async move {
            use futures::StreamExt;
            use kube::runtime::watcher;
            let api: Api<k8s_openapi::api::core::v1::Namespace> = Api::all(client.clone());
            loop {
                // Fetch the server version once per (re)connection so the
                // connected state can report it.
                match client.apiserver_version().await {
                    Ok(info) => channel.set_state(ConnState::Connected {
                        version: info.git_version,
                        platform: info.platform,
                    }),
                    Err(err) => {
                        channel.set_state(ConnState::Disconnected {
                            reason: err.to_string(),
                        });
                        // Backoff before probing again; the watcher below
                        // handles steady-state reconnects, this loop is the
                        // outermost safety net.
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        continue;
                    }
                }

                let mut stream = Box::pin(watcher(api.clone(), watcher::Config::default()));
                while let Some(event) = stream.next().await {
                    match event {
                        Ok(_) => {
                            // Any successful watch event proves connectivity;
                            // no-op if already connected.
                            if !matches!(channel.state(), ConnState::Connected { .. }) {
                                match client.apiserver_version().await {
                                    Ok(info) => channel.set_state(ConnState::Connected {
                                        version: info.git_version,
                                        platform: info.platform,
                                    }),
                                    Err(_) => channel.set_state(ConnState::Connecting),
                                }
                            }
                        }
                        Err(err) => {
                            // watcher retries internally with backoff; surface
                            // the degraded state immediately.
                            channel.set_state(ConnState::Disconnected {
                                reason: err.to_string(),
                            });
                        }
                    }
                }
                warn!("kubernetes watch stream ended; reconnecting");
                channel.set_state(ConnState::Connecting);
            }
        });
    }
}
