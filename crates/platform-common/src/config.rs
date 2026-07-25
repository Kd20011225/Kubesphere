//! Runtime configuration loaded from environment variables (`.env` supported).
//!
//! `DATABASE_URL` is the only required variable and must come from the
//! environment (or a secrets manager); it is never committed to the repo.

use std::{env, time::Duration};

#[derive(Debug, Clone)]
pub struct Config {
    /// e.g. `postgres://postgres:postgres@127.0.0.1:5432/task_reservation`
    pub database_url: String,
    /// Address the HTTP server binds to, e.g. `0.0.0.0:8080`.
    pub bind_addr: String,
    /// Max size of the SQLx connection pool.
    pub db_max_connections: u32,
    /// Hard deadline for any single request; expired requests get 503 TIMEOUT.
    pub request_timeout: Duration,
    /// Maximum accepted request body size in bytes; larger bodies get 413.
    pub body_limit_bytes: usize,
    /// CORS whitelist. Empty = cross-origin browser access disabled.
    /// `*` is accepted but discouraged outside local development.
    pub cors_allowed_origins: Vec<String>,
    /// Fixed-window rate limit: maximum requests per window per source IP.
    pub rate_limit_per_second: u32,
    /// Length of the fixed rate-limit window in seconds (minimum 1).
    pub rate_limit_window_secs: u64,
    /// Optional directory of the built web console (`web/dist`). Unset =
    /// API-only mode; no static content is served.
    pub web_root: Option<String>,
    /// Allow Kubernetes write operations (create/update/delete/apply/secret
    /// reveal). Defaults to `false`: while the platform has no end-user
    /// authentication (ADR 0005), an unauthenticated write proxy with a
    /// cluster-write identity must be an explicit, deliberate choice.
    pub kube_writes_enabled: bool,

    // --- M2 identity (ADR 0005) -------------------------------------------
    /// Require authentication on every non-public route. Defaults to `false`
    /// during the M2 rollout; flipped to true once every route is protected.
    pub auth_required: bool,
    /// OIDC issuer URL. When set, OIDC Authorization Code + PKCE is enabled.
    pub oidc_issuer: Option<String>,
    pub oidc_client_id: Option<String>,
    pub oidc_client_secret: Option<String>,
    pub oidc_redirect_url: Option<String>,
    /// Enable local argon2 break-glass login (ADR 0005). Defaults to false.
    pub breakglass_enabled: bool,
    /// PEM RSA private key used to sign platform JWTs (M2). When absent the
    /// binary generates an ephemeral key (dev/test only).
    pub jwt_signing_key_pem: Option<String>,
    /// Public origin of the SPA, for post-login redirect.
    pub ui_origin: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable: {0}")]
    Missing(&'static str),
    #[error("environment variable {name} has an invalid value: {value}")]
    Invalid { name: &'static str, value: String },
}

fn parse_env<T>(name: &'static str, default: T) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
{
    match env::var(name) {
        Ok(raw) => raw
            .parse::<T>()
            .map_err(|_| ConfigError::Invalid { name, value: raw }),
        Err(_) => Ok(default),
    }
}

/// Parse a comma-separated origin whitelist; whitespace tolerated, empty
/// entries dropped, empty input = CORS disabled.
fn parse_cors_origins(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        // Load .env if present; ignore errors (file is optional and must not
        // contain real credentials — see README "Secrets" section).
        dotenvy::dotenv().ok();

        let database_url =
            env::var("DATABASE_URL").map_err(|_| ConfigError::Missing("DATABASE_URL"))?;

        let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());

        let db_max_connections = parse_env("DB_MAX_CONNECTIONS", 10u32)?;
        let request_timeout_ms = parse_env("REQUEST_TIMEOUT_MS", 30_000u64)?;
        let body_limit_bytes = parse_env("BODY_LIMIT_BYTES", 1_048_576usize)?;
        let rate_limit_per_second = parse_env("RATE_LIMIT_PER_SECOND", 100u32)?;
        let rate_limit_window_secs = parse_env("RATE_LIMIT_WINDOW_SECS", 1u64)?;
        let web_root = env::var("WEB_ROOT").ok().filter(|v| !v.is_empty());
        let kube_writes_enabled = parse_env("KUBE_WRITES_ENABLED", false)?;

        let cors_allowed_origins =
            parse_cors_origins(&env::var("CORS_ALLOWED_ORIGINS").unwrap_or_default());

        // M2 identity.
        let auth_required = parse_env("AUTH_REQUIRED", false)?;
        let oidc_issuer = env::var("OIDC_ISSUER").ok().filter(|v| !v.is_empty());
        let oidc_client_id = env::var("OIDC_CLIENT_ID").ok().filter(|v| !v.is_empty());
        let oidc_client_secret = env::var("OIDC_CLIENT_SECRET")
            .ok()
            .filter(|v| !v.is_empty());
        let oidc_redirect_url = env::var("OIDC_REDIRECT_URL").ok().filter(|v| !v.is_empty());
        let breakglass_enabled = parse_env("BREAKGLASS_ENABLED", false)?;
        let jwt_signing_key_pem = env::var("JWT_SIGNING_KEY_PEM")
            .ok()
            .filter(|v| !v.is_empty());
        let ui_origin =
            env::var("UI_ORIGIN").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());

        Ok(Self {
            database_url,
            bind_addr,
            db_max_connections,
            request_timeout: Duration::from_millis(request_timeout_ms),
            body_limit_bytes,
            cors_allowed_origins,
            rate_limit_per_second,
            rate_limit_window_secs,
            web_root,
            kube_writes_enabled,
            auth_required,
            oidc_issuer,
            oidc_client_id,
            oidc_client_secret,
            oidc_redirect_url,
            breakglass_enabled,
            jwt_signing_key_pem,
            ui_origin,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cors_list_parses_comma_separated_origins() {
        let origins = parse_cors_origins(" https://a.example ,https://b.example ,, ");
        assert_eq!(origins, ["https://a.example", "https://b.example"]);
    }

    #[test]
    fn cors_list_empty_disables_cors() {
        assert!(parse_cors_origins("").is_empty());
        assert!(parse_cors_origins("  , ,").is_empty());
    }
}
