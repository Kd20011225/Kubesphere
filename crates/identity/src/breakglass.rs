//! Break-glass local administrator login (ADR 0005): argon2-hashed, disabled by
//! default, intended only for recovery when the IdP is unreachable. The
//! platform never stores OIDC passwords; break-glass is the one local-credential
//! path and it is gated behind `BREAKGLASS_ENABLED`.

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use platform_common::error::AppError;

/// Hash a password with argon2id. Returns the PHC string stored in
/// `users.password_hash`.
pub fn hash_password(plain: &str) -> Result<String, AppError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(plain.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("argon2 hash failed: {e}")))
}

/// Verify a password against a PHC string. Constant-time via argon2.
pub fn verify_password(plain: &str, phc: &str) -> Result<(), AppError> {
    let hash = PasswordHash::new(phc)
        .map_err(|e| AppError::Unauthorized(format!("malformed password hash: {e}")))?;
    Argon2::default()
        .verify_password(plain.as_bytes(), &hash)
        .map_err(|_| AppError::Unauthorized("invalid credentials".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_verify_roundtrip() {
        let h = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", &h).is_ok());
        assert!(verify_password("wrong", &h).is_err());
    }

    #[test]
    fn malformed_hash_rejected() {
        assert!(verify_password("x", "not-a-phc").is_err());
    }
}
