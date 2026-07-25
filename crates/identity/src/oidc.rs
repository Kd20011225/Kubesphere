//! OIDC Authorization Code + PKCE client (ADR 0005).
//!
//! Built on the `openidconnect` crate — the platform never hand-rolls the
//! crypto or the protocol. The flow:
//!   1. `authorization_url()` -> redirect the browser to the IdP with a PKCE
//!      challenge, a `state` CSRF nonce, and an OIDC `nonce`.
//!   2. The IdP redirects back to `/auth/callback?code=...&state=...`.
//!   3. `exchange_code(code, pkce_verifier, nonce)` -> token set; the platform
//!      reads the ID claims, JIT-provisions a user row on first sight, and
//!      issues its own short-lived JWT (see `jwt.rs`).
//!
//! Network calls only happen at request time against the configured issuer; no
//! unit test touches the network. The real round-trip is exercised against Dex
//! in the e2e harness (L8).

use base64::Engine;
use openidconnect::Nonce;
use openidconnect::PkceCodeVerifier;
use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, PkceCodeChallenge,
    RedirectUrl, Scope,
};
use platform_common::error::AppError;
use url::Url;

/// Resolved OIDC issuer config. We cache the discovered `CoreProviderMetadata`
/// (the network call) and rebuild the `openidconnect` client per method —
/// openidconnect 4.0 carries the configured endpoints as type-state, so a
/// client built from discovered metadata has a generic signature that depends
/// on which endpoints the IdP advertises (unnameable in a struct field).
/// Rebuilding from cached metadata is cheap (no I/O) and keeps the inferred
/// type local to each call.
#[derive(Clone)]
pub struct OidcClient {
    metadata: CoreProviderMetadata,
    client_id: ClientId,
    client_secret: Option<ClientSecret>,
    redirect_url: RedirectUrl,
    http: reqwest::Client,
}

/// Everything the caller must keep between the browser redirect and the
/// callback: the PKCE verifier, the CSRF `state` to compare, and the OIDC
/// nonce needed to open the returned id_token.
#[derive(Clone)]
pub struct AuthorizationRequest {
    pub url: Url,
    pub state: String,
    pub pkce_verifier: String,
    pub nonce: Nonce,
}

fn http_client() -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        // Following redirects opens the client up to SSRF; the OIDC spec and
        // the crate docs both say to disable redirects.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::Internal(format!("failed to build OIDC http client: {e}")))
}

impl OidcClient {
    /// Discover the issuer metadata (one HTTPS GET to
    /// `<issuer>/.well-known/openid-configuration`).
    pub async fn discover(
        issuer: &str,
        client_id: &str,
        client_secret: Option<&str>,
        redirect_url: &str,
    ) -> Result<Self, AppError> {
        let http = http_client()?;
        let issuer_url = IssuerUrl::new(issuer.to_string())
            .map_err(|e| AppError::Internal(format!("invalid OIDC issuer url: {e}")))?;
        let metadata = CoreProviderMetadata::discover_async(issuer_url, &http)
            .await
            .map_err(|e| AppError::Internal(format!("OIDC discovery failed: {e}")))?;
        Ok(Self {
            metadata,
            client_id: ClientId::new(client_id.to_string()),
            client_secret: client_secret.map(|s| ClientSecret::new(s.to_string())),
            redirect_url: RedirectUrl::new(redirect_url.to_string())
                .map_err(|e| AppError::Internal(format!("invalid OIDC redirect url: {e}")))?,
            http,
        })
    }

    /// Build the authorization URL with a fresh PKCE challenge, state and
    /// nonce. The `AuthorizationRequest` must be replayed (minus the URL) at
    /// the callback to complete the exchange.
    pub fn authorization_url(&self, extra_scopes: &[&str]) -> AuthorizationRequest {
        let client = CoreClient::from_provider_metadata(
            self.metadata.clone(),
            self.client_id.clone(),
            self.client_secret.clone(),
        )
        .set_redirect_uri(self.redirect_url.clone());
        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let mut auth = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("openid".into()))
            .add_scope(Scope::new("email".into()))
            .add_scope(Scope::new("profile".into()))
            .add_scope(Scope::new("groups".into()))
            .set_pkce_challenge(pkce_challenge);
        for s in extra_scopes {
            auth = auth.add_scope(Scope::new((*s).to_string()));
        }
        let (url, csrf_state, nonce) = auth.url();
        AuthorizationRequest {
            url,
            state: csrf_state.secret().clone(),
            pkce_verifier: pkce_verifier.secret().clone(),
            nonce,
        }
    }

    /// Exchange an authorization code for tokens and open the ID claims. The
    /// `pkce_verifier` and `nonce` must be the ones generated alongside the
    /// authorization URL.
    pub async fn exchange_code(
        &self,
        code: &str,
        pkce_verifier: &str,
        nonce: &Nonce,
    ) -> Result<OidcTokenSet, AppError> {
        use openidconnect::TokenResponse as _;
        let client = CoreClient::from_provider_metadata(
            self.metadata.clone(),
            self.client_id.clone(),
            self.client_secret.clone(),
        )
        .set_redirect_uri(self.redirect_url.clone());
        let token_request = client
            .exchange_code(AuthorizationCode::new(code.to_string()))
            .map_err(|e| AppError::Unauthorized(format!("OIDC client misconfigured: {e}")))?;
        let token_response = token_request
            .set_pkce_verifier(PkceCodeVerifier::new(pkce_verifier.to_string()))
            .request_async(&self.http)
            .await
            .map_err(|e| AppError::Unauthorized(format!("OIDC token exchange failed: {e}")))?;

        let id_token = token_response
            .id_token()
            .ok_or_else(|| AppError::Unauthorized("OIDC provider returned no id_token".into()))?;
        let verifying_key = client.id_token_verifier();
        let claims = id_token
            .claims(&verifying_key, nonce)
            .map_err(|e| AppError::Unauthorized(format!("invalid id_token claims: {e}")))?;

        let subject = claims.subject().to_string();
        let email = claims.email().map(|e| e.as_str().to_string());
        let name = claims
            .name()
            .and_then(|n| n.get(None))
            .map(|n| n.as_str().to_string())
            .unwrap_or_else(|| subject.clone());

        Ok(OidcTokenSet {
            subject,
            display_name: name,
            email,
        })
    }
}

/// Minimal claim set the platform keeps after an OIDC login.
pub struct OidcTokenSet {
    pub subject: String,
    pub display_name: String,
    pub email: Option<String>,
}

/// Encode an opaque `state`+`verifier`+`nonce` triple into a short signed
/// cookie value. Signed with HMAC-SHA256 over a per-process key (L7 hardens to
/// a configured key). Format: base64url(payload) "." base64url(tag).
pub fn sign_state(secret: &[u8], state: &str, verifier: &str, nonce: &str) -> String {
    use sha2::{Digest, Sha256};
    let payload = format!("{state}|{verifier}|{nonce}");
    let mut mac = Sha256::new();
    mac.update(secret);
    mac.update(payload.as_bytes());
    let tag = mac.finalize();
    let e = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    format!("{}.{}", e.encode(payload), e.encode(tag))
}

/// Verify and split a state cookie produced by [`sign_state`].
pub fn verify_state(secret: &[u8], signed: &str) -> Option<(String, String, String)> {
    use sha2::{Digest, Sha256};
    let (payload_b64, tag_b64) = signed.split_once('.')?;
    let e = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let payload = e.decode(payload_b64).ok()?;
    let tag = e.decode(tag_b64).ok()?;
    let mut mac = Sha256::new();
    mac.update(secret);
    mac.update(&payload);
    if mac.finalize().as_slice() != tag.as_slice() {
        return None;
    }
    let s = String::from_utf8(payload).ok()?;
    let parts: Vec<&str> = s.splitn(3, '|').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].to_string(),
        parts[1].to_string(),
        parts[2].to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip() {
        let secret = b"test-secret";
        let signed = sign_state(secret, "abc", "verifier-xyz", "nonce-1");
        let (state, verifier, nonce) = verify_state(secret, &signed).expect("verify");
        assert_eq!(state, "abc");
        assert_eq!(verifier, "verifier-xyz");
        assert_eq!(nonce, "nonce-1");
    }

    #[test]
    fn state_tampered_rejected() {
        let secret = b"test-secret";
        let mut signed = sign_state(secret, "abc", "verifier-xyz", "n");
        let tag_char = signed.rfind('.').unwrap() + 1;
        let bytes = unsafe { signed.as_bytes_mut() };
        bytes[tag_char] ^= 0x01;
        assert!(verify_state(secret, &signed).is_none());
    }

    #[test]
    fn state_wrong_secret_rejected() {
        let signed = sign_state(b"secret-a", "abc", "v", "n");
        assert!(verify_state(b"secret-b", &signed).is_none());
    }
}
