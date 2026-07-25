//! Platform binary: composes platform-core with its extensions.
//!
//! This is the ONLY place that knows the full extension list — core stays
//! extension-agnostic (ADR 0002).

use std::time::Duration;

use identity::jwt::JwtAuthority;
use platform_common::config::Config;
use platform_core::{
    CoreState, MiddlewareConfig, kube_channel::KubeChannel, openapi::build_openapi,
};
use sqlx::postgres::PgPoolOptions;
use tracing::{info, warn};
use utoipa::OpenApi;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    platform_core::telemetry::init_tracing();

    let config = Config::from_env()?;

    // Install the metrics recorder before anything records a metric.
    let metrics_handle = platform_core::metrics::install();

    let pool = PgPoolOptions::new()
        .max_connections(config.db_max_connections)
        .connect(&config.database_url)
        .await?;
    info!("database connection pool established");

    // Extensions own and run their own migrations.
    reservation::migrate(&pool).await?;
    identity::migrate(&pool).await?;
    info!("database migrations applied");

    // Kubernetes channel (M1): in-cluster config first, kubeconfig fallback.
    // The monitor keeps the connectivity state current via watch + backoff.
    let kube = KubeChannel::connect().await;
    kube.spawn_monitor();

    // M2 identity: build the JWT authority (ephemeral key unless configured),
    // discover OIDC if configured, and bootstrap the identity bundle. Falls
    // back to DenyAll if neither OIDC nor break-glass is set (core-only).
    let authority = jwt_authority(&config)?;
    let oidc = match (
        &config.oidc_issuer,
        &config.oidc_client_id,
        &config.oidc_redirect_url,
    ) {
        (Some(iss), Some(cid), Some(redir)) => {
            info!(issuer = %iss, "OIDC configured; discovering provider metadata");
            match identity::oidc::OidcClient::discover(
                iss,
                cid,
                config.oidc_client_secret.as_deref(),
                redir,
            )
            .await
            {
                Ok(c) => Some(c),
                Err(e) => {
                    warn!(error = %e, "OIDC discovery failed; OIDC login unavailable at startup (will not retry)");
                    None
                }
            }
        }
        _ => {
            info!("OIDC not configured (set OIDC_ISSUER/OIDC_CLIENT_ID/OIDC_REDIRECT_URL)");
            None
        }
    };

    if config.breakglass_enabled {
        info!("break-glass login ENABLED (BREAKGLASS_ENABLED=true)");
    }
    // Provision a default break-glass admin when explicitly asked via env
    // (operator sets the password). Best-effort; logged on failure.
    if let (true, Some(user), Some(pw)) = (
        config.breakglass_enabled,
        std::env::var("BREAKGLASS_BOOTSTRAP_USER")
            .ok()
            .filter(|v| !v.is_empty()),
        std::env::var("BREAKGLASS_BOOTSTRAP_PASSWORD")
            .ok()
            .filter(|v| !v.is_empty()),
    ) {
        match identity::service::seed::provision_breakglass_admin(&pool, &user, &pw).await {
            Ok(_) => info!(user = %user, "break-glass admin provisioned"),
            Err(e) => warn!(error = %e, "failed to provision break-glass admin"),
        }
    }

    let state_secret = state_secret();
    let bundle = identity::IdentityBundle::bootstrap(
        pool.clone(),
        authority,
        oidc,
        config.breakglass_enabled,
        config.ui_origin.clone(),
        state_secret,
    )
    .await?;

    let openapi = build_openapi(vec![
        reservation::openapi::ReservationApiDoc::openapi(),
        kubernetes::openapi::openapi(),
        identity::openapi::IdentityApiDoc::openapi(),
    ]);

    let state = CoreState::new(pool.clone(), metrics_handle)
        .with_kube(kube)
        .with_kube_writes(config.kube_writes_enabled)
        .with_identity(bundle.provider.clone())
        .with_session(bundle.session.clone())
        .with_authz(bundle.authz.clone())
        .with_auth_service(bundle.auth_service_arc())
        .with_auth_required(config.auth_required);
    if config.kube_writes_enabled {
        info!("kubernetes writes ENABLED (KUBE_WRITES_ENABLED=true)");
    } else {
        info!("kubernetes writes disabled (read-only mode; set KUBE_WRITES_ENABLED=true to allow)");
    }
    if config.auth_required {
        info!("authentication REQUIRED on all non-public routes");
    } else {
        info!("authentication optional (AUTH_REQUIRED=false during M2 rollout)");
    }

    let app = platform_core::build_router(
        state,
        &MiddlewareConfig::from(&config),
        vec![
            reservation::routes(pool.clone()),
            kubernetes::routes(config.kube_writes_enabled),
            bundle.routes(),
        ],
        openapi,
    );

    // Optional static console (web/dist). API paths never fall through to it.
    let app = match &config.web_root {
        Some(root) => {
            info!(root, "serving web console");
            platform_core::web::mount_console(app, root)
        }
        None => app,
    };

    platform_core::metrics::spawn_pool_metrics(pool.clone(), Duration::from_secs(15));

    platform_core::serve(app, &config.bind_addr, pool).await
}

/// Build the JWT signing authority. Uses the configured PEM key when present;
/// otherwise generates an ephemeral RSA keypair (dev/test only — logged loudly).
fn jwt_authority(
    config: &Config,
) -> Result<JwtAuthority, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(pem) = &config.jwt_signing_key_pem {
        // For an asymmetric pair the operator provides both halves; for M2 we
        // accept a single private PEM and derive the public half.
        use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
        let key = rsa::RsaPrivateKey::from_pkcs8_pem(pem)
            .map_err(|e| format!("invalid JWT_SIGNING_KEY_PEM: {e}"))?;
        let priv_pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .map_err(|e| format!("encode private: {e}"))?;
        let pub_pem = key
            .to_public_key()
            .to_public_key_pem(rsa::pkcs8::LineEnding::LF)
            .map_err(|e| format!("encode public: {e}"))?;
        Ok(JwtAuthority::from_pem(
            priv_pem.as_bytes(),
            pub_pem.as_bytes(),
            "k3s-platform",
        )?)
    } else {
        warn!(
            "JWT_SIGNING_KEY_PEM unset — generating an EPHEMERAL keypair (tokens invalidate on restart; production must set this)"
        );
        use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
        let mut rng = rand::thread_rng();
        let key = rsa::RsaPrivateKey::new(&mut rng, 2048).map_err(|e| format!("gen key: {e}"))?;
        let priv_pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .map_err(|e| format!("encode private: {e}"))?;
        let pub_pem = key
            .to_public_key()
            .to_public_key_pem(rsa::pkcs8::LineEnding::LF)
            .map_err(|e| format!("encode public: {e}"))?;
        Ok(JwtAuthority::from_pem(
            priv_pem.as_bytes(),
            pub_pem.as_bytes(),
            "k3s-platform",
        )?)
    }
}

/// Per-process state-cookie signing key. From env (hex/base64) if set, else
/// random (tokens' state cookies invalidate on restart).
fn state_secret() -> [u8; 32] {
    use base64::Engine;
    if let Ok(raw) = std::env::var("AUTH_STATE_SECRET")
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw.trim())
        && bytes.len() >= 32
    {
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes[..32]);
        return out;
    }
    warn!("AUTH_STATE_SECRET unset — generating an ephemeral state-cookie key");
    let mut out = [0u8; 32];
    use rand::RngCore;
    rand::thread_rng().fill_bytes(&mut out);
    out
}
