//! OAuth2 resource-server authentication: HS256 JWT bearer-token validation and
//! scope enforcement. AgentMesh validates access tokens here; issuing them
//! (authorization-code / client-credentials) is the job of a dedicated identity
//! service (see the companion `AuthGate` project).

use chrono::Utc;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors raised while authenticating a request.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// No bearer token was supplied.
    #[error("missing bearer token")]
    Missing,
    /// The token was malformed, expired, or had a bad signature.
    #[error("invalid token")]
    Invalid,
    /// The token lacked a required scope.
    #[error("insufficient scope: '{0}' required")]
    InsufficientScope(&'static str),
}

impl AuthError {
    /// Stable code for logging / API surfaces.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            AuthError::Missing => "missing_token",
            AuthError::Invalid => "invalid_token",
            AuthError::InsufficientScope(_) => "insufficient_scope",
        }
    }
}

/// The validated claims carried by an access token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claims {
    /// Subject (the authenticated principal / client id).
    pub sub: String,
    /// Tenant the principal is scoped to.
    pub tenant: String,
    /// Space-delimited OAuth2 scopes.
    pub scope: String,
    /// Expiry (unix seconds).
    pub exp: usize,
}

impl Claims {
    /// Whether the claims include the given scope.
    #[must_use]
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scope.split_whitespace().any(|s| s == scope)
    }
}

/// HS256 signing/verification configuration.
#[derive(Clone)]
pub struct AuthConfig {
    secret: Vec<u8>,
    /// When false, authentication is bypassed (development only).
    pub enforce: bool,
}

impl AuthConfig {
    /// Builds an enforcing config from a shared secret.
    #[must_use]
    pub fn new(secret: impl Into<Vec<u8>>) -> Self {
        Self {
            secret: secret.into(),
            enforce: true,
        }
    }

    /// A non-enforcing config for local development / demos.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            secret: b"dev-secret".to_vec(),
            enforce: false,
        }
    }

    /// Issues a signed token (used by tests and the client-credentials helper).
    ///
    /// # Errors
    /// Returns [`AuthError::Invalid`] if signing fails.
    pub fn issue(
        &self,
        sub: &str,
        tenant: &str,
        scope: &str,
        ttl_secs: i64,
    ) -> Result<String, AuthError> {
        let exp = (Utc::now().timestamp() + ttl_secs).max(0) as usize;
        let claims = Claims {
            sub: sub.to_owned(),
            tenant: tenant.to_owned(),
            scope: scope.to_owned(),
            exp,
        };
        encode(
            &Header::default(),
            &claims,
            &EncodingKey::from_secret(&self.secret),
        )
        .map_err(|_| AuthError::Invalid)
    }

    /// Verifies a bearer token, returning its claims.
    ///
    /// # Errors
    /// Returns [`AuthError`] if missing, malformed, expired, or bad-signature.
    pub fn verify(&self, token: Option<&str>) -> Result<Claims, AuthError> {
        if !self.enforce {
            return Ok(Claims {
                sub: "dev".into(),
                tenant: "dev".into(),
                scope: "runs:read runs:write".into(),
                exp: usize::MAX,
            });
        }
        let token = token.ok_or(AuthError::Missing)?;
        let data = decode::<Claims>(
            token,
            &DecodingKey::from_secret(&self.secret),
            &Validation::default(),
        )
        .map_err(|_| AuthError::Invalid)?;
        Ok(data.claims)
    }
}

/// Per-request bearer token, injected into the GraphQL context by the HTTP layer.
#[derive(Debug, Clone, Default)]
pub struct BearerToken(pub Option<String>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_then_verify_roundtrips() {
        let cfg = AuthConfig::new(b"topsecret".to_vec());
        let token = cfg
            .issue("client-1", "acme", "runs:read runs:write", 60)
            .unwrap();
        let claims = cfg.verify(Some(&token)).unwrap();
        assert_eq!(claims.tenant, "acme");
        assert!(claims.has_scope("runs:write"));
        assert!(!claims.has_scope("admin"));
    }

    #[test]
    fn missing_and_invalid_tokens_are_rejected() {
        let cfg = AuthConfig::new(b"topsecret".to_vec());
        assert_eq!(cfg.verify(None).unwrap_err(), AuthError::Missing);
        assert_eq!(cfg.verify(Some("garbage")).unwrap_err(), AuthError::Invalid);
    }

    #[test]
    fn disabled_config_bypasses() {
        let cfg = AuthConfig::disabled();
        let claims = cfg.verify(None).unwrap();
        assert!(claims.has_scope("runs:write"));
    }

    #[test]
    fn wrong_secret_fails() {
        let a = AuthConfig::new(b"secret-a".to_vec());
        let b = AuthConfig::new(b"secret-b".to_vec());
        let token = a.issue("c", "t", "runs:read", 60).unwrap();
        assert!(b.verify(Some(&token)).is_err());
    }
}
