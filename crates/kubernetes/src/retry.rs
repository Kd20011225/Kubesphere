//! Retry boundary for idempotent Kubernetes reads.
//!
//! Only operations that are safe to repeat (GET / list) go through this
//! helper. Transient failures (transport errors, 429, 5xx) are retried with
//! exponential backoff; 4xx responses fail immediately. Writes are NOT
//! retried here — idempotent writes use server-side apply (see `apply.rs`),
//! and non-idempotent writes surface their error to the caller unchanged.

use std::{future::Future, time::Duration};

use platform_common::error::AppError;

use crate::error;

const MAX_ATTEMPTS: u32 = 3;
const BASE_DELAY: Duration = Duration::from_millis(150);

pub async fn read<F, Fut, T>(op: F) -> Result<T, AppError>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<T, kube::Error>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        match op().await {
            Ok(value) => return Ok(value),
            Err(err) if attempt < MAX_ATTEMPTS && error::is_transient(&err) => {
                let delay = BASE_DELAY * 2u32.pow(attempt - 1);
                tracing::warn!(
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    error = %err,
                    "transient kubernetes error; retrying idempotent read"
                );
                tokio::time::sleep(delay).await;
            }
            Err(err) => return Err(error::map(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_classification() {
        let status = |code: u16| {
            kube::Error::Api(Box::new(kube::core::Status {
                code,
                message: String::new(),
                reason: String::new(),
                ..Default::default()
            }))
        };
        assert!(error::is_transient(&status(429)));
        assert!(error::is_transient(&status(500)));
        assert!(error::is_transient(&status(503)));
        assert!(!error::is_transient(&status(400)));
        assert!(!error::is_transient(&status(403)));
        assert!(!error::is_transient(&status(404)));
        assert!(!error::is_transient(&status(409)));
    }
}
