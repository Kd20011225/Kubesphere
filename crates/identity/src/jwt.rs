//! Platform session JWTs (ADR 0005: jsonwebtoken, RS256, asymmetric keys).
//!
//! The platform issues a short-lived access token after a successful OIDC code
//! exchange or break-glass login. The token carries the user id, subject and
//! groups — never the OIDC password. Verification uses the public half of the
//! platform key; only the platform ever signs.

use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use platform_common::{error::AppError, principal::Principal};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Access-token lifetime. Short, because the platform re-issues on refresh.
pub const ACCESS_TOKEN_TTL: i64 = 15 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub iss: String,
    pub sub: String,
    pub uid: String,
    /// OIDC groups, serialized as a JSON array claim.
    pub groups: Vec<String>,
    pub iat: i64,
    pub exp: i64,
    pub jti: String,
}

/// Holder of the platform signing keypair.
pub struct JwtAuthority {
    encoding: EncodingKey,
    decoding: DecodingKey,
    issuer: String,
}

impl JwtAuthority {
    /// From PEM-encoded RSA private/public key material.
    pub fn from_pem(
        private_pem: &[u8],
        public_pem: &[u8],
        issuer: impl Into<String>,
    ) -> Result<Self, AppError> {
        let encoding = EncodingKey::from_rsa_pem(private_pem)
            .map_err(|e| AppError::Internal(format!("invalid JWT signing key: {e}")))?;
        let decoding = DecodingKey::from_rsa_pem(public_pem)
            .map_err(|e| AppError::Internal(format!("invalid JWT verifying key: {e}")))?;
        Ok(Self {
            encoding,
            decoding,
            issuer: issuer.into(),
        })
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// Issue an access token for a principal. Returns the token and its
    /// expiry (for revocation bookkeeping).
    pub fn issue(
        &self,
        principal: &Principal,
    ) -> Result<(String, chrono::DateTime<Utc>), AppError> {
        let now = Utc::now();
        let exp = now + Duration::seconds(ACCESS_TOKEN_TTL);
        let jti = Uuid::new_v4().to_string();
        let claims = Claims {
            iss: self.issuer.clone(),
            sub: principal.subject.clone(),
            uid: principal.user_id.to_string(),
            groups: principal.groups.clone(),
            iat: now.timestamp(),
            exp: exp.timestamp(),
            jti: jti.clone(),
        };
        let token = encode(&Header::new(Algorithm::RS256), &claims, &self.encoding)
            .map_err(|e| AppError::Internal(format!("failed to sign token: {e}")))?;
        Ok((token, exp))
    }

    /// Validate a token, returning its claims. Does NOT check revocation (the
    /// SessionStore does that); only signature + expiry + issuer.
    pub fn validate(&self, token: &str) -> Result<Claims, AppError> {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[&self.issuer]);
        validation.validate_exp = true;
        let data = decode::<Claims>(token, &self.decoding, &validation)
            .map_err(|_| AppError::Unauthorized("invalid or expired token".into()))?;
        Ok(data.claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform_common::principal::IdentitySource;

    fn test_authority() -> JwtAuthority {
        // Generate a throwaway RSA keypair for unit tests (no network, no files).
        let mut rng = rand::thread_rng();
        let bits = 2048;
        let priv_key = rsa::RsaPrivateKey::new(&mut rng, bits).expect("generate test key");
        use rsa::pkcs8::EncodePrivateKey;
        use rsa::pkcs8::EncodePublicKey;
        let private_pem = priv_key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .expect("encode private")
            .as_bytes()
            .to_vec();
        let public_pem = priv_key
            .to_public_key()
            .to_public_key_pem(rsa::pkcs8::LineEnding::LF)
            .expect("encode public")
            .as_bytes()
            .to_vec();
        JwtAuthority::from_pem(&private_pem, &public_pem, "test-platform").expect("authority")
    }

    fn sample_principal() -> Principal {
        Principal {
            user_id: Uuid::new_v4(),
            subject: "alice".into(),
            display_name: "Alice".into(),
            email: None,
            source: IdentitySource::Oidc,
            groups: vec!["sre".into()],
            tenant_scope: None,
            jti: None,
        }
    }

    #[test]
    fn issued_token_validates() {
        let auth = test_authority();
        let principal = sample_principal();
        let (token, _) = auth.issue(&principal).expect("issue");
        let claims = auth.validate(&token).expect("validate");
        assert_eq!(claims.sub, "alice");
        assert_eq!(claims.groups, vec!["sre".to_string()]);
    }

    #[test]
    fn foreign_token_rejected() {
        let a = test_authority();
        let b = test_authority();
        let (token, _) = a.issue(&sample_principal()).expect("issue");
        assert!(b.validate(&token).is_err());
    }

    #[test]
    fn tampered_token_rejected() {
        let auth = test_authority();
        let (token, _) = auth.issue(&sample_principal()).expect("issue");
        let mut bytes = token.into_bytes();
        bytes[20] ^= 0xff;
        assert!(
            auth.validate(&String::from_utf8(bytes).unwrap_or_default())
                .is_err()
        );
    }
}
