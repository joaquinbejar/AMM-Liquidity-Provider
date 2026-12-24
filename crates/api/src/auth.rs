//! Authentication and role based access control.
//!
//! Requests authenticate with a JWT (`Authorization: Bearer`) or an API key
//! (`X-API-Key`). Browsers cannot set headers on WebSocket handshakes, so those
//! may send the credential as a `clmm.auth.<credential>` subprotocol instead.

use crate::error::ErrorResponse;
use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, errors::ErrorKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;

/// WebSocket subprotocol spoken by the server.
pub const WS_PROTOCOL: &str = "clmm.v1";

/// Prefix of the WebSocket subprotocol that carries a credential.
pub const WS_AUTH_PREFIX: &str = "clmm.auth.";

/// Minimum length of the JWT secret, matching the HS256 output size.
const MIN_JWT_SECRET_LEN: usize = 32;

/// Minimum length of an API key.
const MIN_API_KEY_LEN: usize = 16;

/// Placeholders published in this repository at some point: never valid secrets.
const PUBLISHED_SECRETS: [&str; 5] = [
    "default-secret-change-in-production",
    "your-super-secret-jwt-key-change-in-production",
    "your-secret-key-change-in-production",
    "change-this-to-a-secure-random-string",
    "change-this-in-production",
];

/// JWT claims structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// Subject (user ID).
    pub sub: String,
    /// Expiration time (Unix timestamp).
    pub exp: u64,
    /// Issued at time (Unix timestamp).
    pub iat: u64,
    /// User roles.
    #[serde(default)]
    pub roles: Vec<String>,
}

impl Claims {
    /// Creates new claims.
    pub fn new(sub: impl Into<String>, exp: u64, roles: Vec<String>) -> Self {
        Self {
            sub: sub.into(),
            exp,
            iat: unix_now(),
            roles,
        }
    }

    /// Returns the most privileged known role, if any.
    #[must_use]
    pub fn highest_role(&self) -> Option<Role> {
        self.roles.iter().filter_map(|r| Role::from_str(r)).max()
    }
}

/// User roles for access control, from least to most privileged.
///
/// Each role includes the permissions of the previous ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// Read-only access.
    ReadOnly,
    /// Can execute operations.
    Execute,
    /// Full administrative access.
    Admin,
}

impl Role {
    /// Converts role to string.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Execute => "execute",
            Self::Admin => "admin",
        }
    }

    /// Parses role from string.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "read_only" | "readonly" => Some(Self::ReadOnly),
            "execute" => Some(Self::Execute),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// Invalid authentication configuration. Messages never include secrets.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthConfigError {
    /// Authentication is required but nobody could authenticate.
    #[error(
        "authentication is required but neither JWT_SECRET nor API_KEYS is set \
         (set API_REQUIRE_AUTH=false only for local development)"
    )]
    NoCredentials,
    /// The JWT secret is too short.
    #[error("JWT_SECRET must have at least {MIN_JWT_SECRET_LEN} bytes")]
    WeakJwtSecret,
    /// The JWT secret is a public placeholder.
    #[error("JWT_SECRET is a published placeholder: generate your own")]
    PublishedJwtSecret,
    /// An API key is too short or has characters that a WebSocket cannot carry.
    #[error(
        "API_KEYS entry {0} must have at least {MIN_API_KEY_LEN} characters, \
         using only letters, digits, '-' and '_'"
    )]
    WeakApiKey(usize),
    /// An API key has an unknown role.
    #[error("API_KEYS entry {0} has an unknown role: use read_only, execute or admin")]
    UnknownRole(usize),
}

/// Authentication configuration.
#[derive(Clone)]
pub struct AuthConfig {
    /// JWT secret key. Without it, JWTs are rejected.
    pub jwt_secret: Option<String>,
    /// Valid API keys and the role each one grants.
    pub api_keys: HashMap<String, Role>,
    /// Whether authentication is required.
    pub require_auth: bool,
    /// Token expiration time in seconds.
    pub token_expiry_secs: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            jwt_secret: None,
            api_keys: HashMap::new(),
            require_auth: true,
            token_expiry_secs: 3600, // 1 hour
        }
    }
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("jwt_secret", &self.jwt_secret.as_ref().map(|_| "***"))
            .field("api_keys", &self.api_keys.len())
            .field("require_auth", &self.require_auth)
            .field("token_expiry_secs", &self.token_expiry_secs)
            .finish()
    }
}

impl AuthConfig {
    /// Parses `key[:role]` entries separated by commas.
    ///
    /// A key without a role is read only.
    ///
    /// # Errors
    /// Returns an error if a key is too short or its role is unknown.
    pub fn parse_api_keys(raw: &str) -> Result<HashMap<String, Role>, AuthConfigError> {
        let mut keys = HashMap::new();
        let entries = raw.split(',').map(str::trim).filter(|e| !e.is_empty());

        for (index, entry) in entries.enumerate() {
            let position = index + 1;
            let (key, role) = match entry.rsplit_once(':') {
                Some((key, role)) => (
                    key,
                    Role::from_str(role).ok_or(AuthConfigError::UnknownRole(position))?,
                ),
                None => (entry, Role::ReadOnly),
            };
            let valid_chars = key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if key.len() < MIN_API_KEY_LEN || !valid_chars {
                return Err(AuthConfigError::WeakApiKey(position));
            }
            keys.insert(key.to_string(), role);
        }

        Ok(keys)
    }

    /// Checks that the configuration is safe to serve requests with.
    ///
    /// # Errors
    /// Returns an error if the JWT secret is weak or published, or if
    /// authentication is required and no credential is configured.
    pub fn validate(&self) -> Result<(), AuthConfigError> {
        if let Some(secret) = &self.jwt_secret {
            if PUBLISHED_SECRETS.contains(&secret.as_str()) {
                return Err(AuthConfigError::PublishedJwtSecret);
            }
            if secret.len() < MIN_JWT_SECRET_LEN {
                return Err(AuthConfigError::WeakJwtSecret);
            }
        }
        if self.require_auth && self.jwt_secret.is_none() && self.api_keys.is_empty() {
            return Err(AuthConfigError::NoCredentials);
        }
        Ok(())
    }
}

/// Authentication state shared across handlers.
#[derive(Clone)]
pub struct AuthState {
    config: Arc<AuthConfig>,
}

impl AuthState {
    /// Creates a new authentication state.
    pub fn new(config: AuthConfig) -> Self {
        Self {
            config: Arc::new(config),
        }
    }

    /// Returns the role granted by an API key.
    #[must_use]
    pub fn api_key_role(&self, key: &str) -> Option<Role> {
        self.config.api_keys.get(key).copied()
    }

    /// Validates the signature and expiration of a JWT.
    ///
    /// # Errors
    /// Returns an error if the token is malformed, expired or not signed with
    /// the configured secret, or if no secret is configured.
    pub fn validate_jwt(&self, token: &str) -> Result<Claims, AuthError> {
        let secret = self
            .config
            .jwt_secret
            .as_ref()
            .ok_or(AuthError::InvalidToken)?;

        let key =
            DecodingKey::from_secret(secret.as_bytes()).map_err(|_| AuthError::InvalidToken)?;
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;

        jsonwebtoken::decode::<Claims>(token, &key, &validation)
            .map(|data| data.claims)
            .map_err(|e| match e.kind() {
                ErrorKind::ExpiredSignature => AuthError::TokenExpired,
                _ => AuthError::InvalidToken,
            })
    }

    /// Creates a signed JWT for a user.
    ///
    /// # Errors
    /// Returns an error if no secret is configured or signing fails.
    pub fn create_token(&self, user_id: &str, roles: Vec<String>) -> Result<String, AuthError> {
        let secret = self
            .config
            .jwt_secret
            .as_ref()
            .ok_or(AuthError::TokenCreationFailed)?;
        let key = EncodingKey::from_secret(secret.as_bytes())
            .map_err(|_| AuthError::TokenCreationFailed)?;
        let claims = Claims::new(user_id, unix_now() + self.config.token_expiry_secs, roles);

        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &key)
            .map_err(|_| AuthError::TokenCreationFailed)
    }

    /// Checks if authentication is required.
    #[must_use]
    pub fn require_auth(&self) -> bool {
        self.config.require_auth
    }

    /// Checks that the request credentials grant at least `required`.
    ///
    /// # Errors
    /// Returns an error if the credentials are missing, invalid or insufficient.
    pub fn authorize(&self, headers: &HeaderMap, required: Role) -> Result<(), AuthError> {
        if !self.config.require_auth {
            return Ok(());
        }

        let role = match extract_auth(headers).ok_or(AuthError::MissingAuth)? {
            AuthMethod::Bearer(token) => self
                .validate_jwt(&token)?
                .highest_role()
                .ok_or(AuthError::InsufficientPermissions)?,
            AuthMethod::ApiKey(key) => self.api_key_role(&key).ok_or(AuthError::InvalidApiKey)?,
        };

        if role < required {
            return Err(AuthError::InsufficientPermissions);
        }
        Ok(())
    }
}

/// Authentication errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// Missing authentication header.
    #[error("Missing authentication")]
    MissingAuth,
    /// Invalid token format or signature.
    #[error("Invalid token")]
    InvalidToken,
    /// Token has expired.
    #[error("Token expired")]
    TokenExpired,
    /// Invalid API key.
    #[error("Invalid API key")]
    InvalidApiKey,
    /// Insufficient permissions.
    #[error("Insufficient permissions")]
    InsufficientPermissions,
    /// Token creation failed.
    #[error("Failed to create token")]
    TokenCreationFailed,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::MissingAuth | Self::InvalidToken | Self::TokenExpired | Self::InvalidApiKey => {
                (StatusCode::UNAUTHORIZED, "UNAUTHORIZED")
            }
            Self::InsufficientPermissions => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            Self::TokenCreationFailed => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
        };

        let body = ErrorResponse {
            code: code.to_string(),
            message: self.to_string(),
            details: None,
        };

        (status, Json(body)).into_response()
    }
}

/// Extracts authentication from request headers.
pub fn extract_auth(headers: &HeaderMap) -> Option<AuthMethod> {
    if let Some(value) = headers.get(header::AUTHORIZATION)
        && let Ok(value) = value.to_str()
        && let Some(token) = value.strip_prefix("Bearer ")
    {
        return Some(AuthMethod::Bearer(token.to_string()));
    }

    if let Some(value) = headers.get("X-API-Key")
        && let Ok(key) = value.to_str()
    {
        return Some(AuthMethod::ApiKey(key.to_string()));
    }

    let credential = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)?
        .to_str()
        .ok()?
        .split(',')
        .find_map(|p| p.trim().strip_prefix(WS_AUTH_PREFIX))?
        .to_string();

    // A JWT always has three dot separated parts
    if credential.split('.').count() == 3 {
        Some(AuthMethod::Bearer(credential))
    } else {
        Some(AuthMethod::ApiKey(credential))
    }
}

/// Authentication method.
#[derive(Clone)]
pub enum AuthMethod {
    /// Bearer token (JWT).
    Bearer(String),
    /// API key.
    ApiKey(String),
}

/// Requirement enforced by [`require_role`].
#[derive(Clone)]
pub struct RoleGuard {
    /// Authentication state.
    pub auth: AuthState,
    /// Minimum role.
    pub role: Role,
}

/// Middleware that rejects requests without the role of the guard.
///
/// # Errors
/// Returns an error if the request is not authorized.
pub async fn require_role(
    State(guard): State<RoleGuard>,
    request: Request,
    next: Next,
) -> Result<Response, AuthError> {
    if let Err(e) = guard.auth.authorize(request.headers(), guard.role) {
        warn!(
            method = %request.method(),
            path = request.uri().path(),
            error = %e,
            "Request rejected"
        );
        return Err(e);
    }

    Ok(next.run(request).await)
}

/// Returns the current Unix timestamp in seconds.
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn auth(secret: &str) -> AuthState {
        AuthState::new(AuthConfig {
            jwt_secret: Some(secret.to_string()),
            ..AuthConfig::default()
        })
    }

    #[test]
    fn jwt_roundtrip() {
        let auth = auth(SECRET);
        let token = auth.create_token("user", vec!["execute".into()]).unwrap();

        let claims = auth.validate_jwt(&token).unwrap();

        assert_eq!(claims.sub, "user");
        assert_eq!(claims.highest_role(), Some(Role::Execute));
    }

    #[test]
    fn forged_and_unsigned_tokens_are_rejected() {
        let other = auth("another-secret-another-secret-123");
        let token = other.create_token("user", vec!["admin".into()]).unwrap();
        assert_eq!(
            auth(SECRET).validate_jwt(&token).unwrap_err(),
            AuthError::InvalidToken
        );

        // The payload is intact and only the signature is replaced
        let valid = auth(SECRET)
            .create_token("user", vec!["admin".into()])
            .unwrap();
        let (unsigned, _) = valid.rsplit_once('.').unwrap();
        for forged in [format!("{unsigned}.c2lnbmF0dXJl"), format!("{unsigned}.")] {
            assert!(auth(SECRET).validate_jwt(&forged).is_err());
        }
    }

    #[test]
    fn expired_tokens_are_rejected() {
        let claims = Claims::new("user", unix_now() - 10, vec!["admin".into()]);
        let token = jsonwebtoken::encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(SECRET.as_bytes()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            auth(SECRET).validate_jwt(&token).unwrap_err(),
            AuthError::TokenExpired
        );
    }

    #[test]
    fn roles_are_hierarchical() {
        assert!(Role::Admin > Role::Execute && Role::Execute > Role::ReadOnly);
        assert_eq!(Role::from_str("readonly"), Some(Role::ReadOnly));
        assert_eq!(Role::from_str("unknown"), None);
    }

    #[test]
    fn api_keys_default_to_read_only() {
        let keys = AuthConfig::parse_api_keys(
            "aaaaaaaaaaaaaaaa, bbbbbbbbbbbbbbbb:execute,,cccccccccccccccc:admin",
        )
        .unwrap();

        assert_eq!(keys["aaaaaaaaaaaaaaaa"], Role::ReadOnly);
        assert_eq!(keys["bbbbbbbbbbbbbbbb"], Role::Execute);
        assert_eq!(keys["cccccccccccccccc"], Role::Admin);
        assert_eq!(
            AuthConfig::parse_api_keys("short").unwrap_err(),
            AuthConfigError::WeakApiKey(1)
        );
        assert_eq!(
            AuthConfig::parse_api_keys("aaaaaaaaaaaaaaa/+=").unwrap_err(),
            AuthConfigError::WeakApiKey(1)
        );
        assert_eq!(
            AuthConfig::parse_api_keys("aaaaaaaaaaaaaaaa:root").unwrap_err(),
            AuthConfigError::UnknownRole(1)
        );
    }

    #[test]
    fn unsafe_configurations_are_rejected() {
        let with_secret = |secret: &str| AuthConfig {
            jwt_secret: Some(secret.to_string()),
            ..AuthConfig::default()
        };

        assert_eq!(
            AuthConfig::default().validate(),
            Err(AuthConfigError::NoCredentials)
        );
        assert_eq!(
            with_secret("short").validate(),
            Err(AuthConfigError::WeakJwtSecret)
        );
        for secret in PUBLISHED_SECRETS {
            assert_eq!(
                with_secret(secret).validate(),
                Err(AuthConfigError::PublishedJwtSecret)
            );
        }
        assert!(with_secret(SECRET).validate().is_ok());
    }

    #[test]
    fn debug_output_hides_secrets() {
        let mut config = AuthConfig {
            jwt_secret: Some(SECRET.to_string()),
            ..AuthConfig::default()
        };
        config
            .api_keys
            .insert("aaaaaaaaaaaaaaaa".into(), Role::Admin);

        let debug = format!("{config:?}");

        assert!(!debug.contains(SECRET) && !debug.contains("aaaaaaaaaaaaaaaa"));
    }
}
