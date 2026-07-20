//! Structured logging setup (tracing). Text by default, JSON with
//! `LOG_FORMAT=json`; filtering via `RUST_LOG`.

use tracing_subscriber::EnvFilter;

/// Initialize the global tracing subscriber. Call once at process start.
pub fn init_tracing() {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"));
    let fmt = tracing_subscriber::fmt().with_env_filter(env_filter);
    if std::env::var("LOG_FORMAT").as_deref() == Ok("json") {
        fmt.json().init();
    } else {
        fmt.init();
    }
}
