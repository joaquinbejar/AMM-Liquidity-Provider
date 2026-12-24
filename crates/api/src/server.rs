//! Server configuration and startup.

use crate::auth::AuthConfig;
use crate::handlers::health::init_start_time;
use crate::middleware::{RateLimit, RateLimiter, rate_limit, request_logging};
use crate::openapi::ApiDoc;
use crate::routes::create_versioned_router;
use crate::state::{ApiConfig, AppState};
use crate::tracking::TrackingConfig;
use anyhow::Context;
use axum::{
    Router,
    http::{HeaderName, HeaderValue, Method, header},
    middleware,
};
use clmm_lp_execution::prelude::MonitorConfig;
use clmm_lp_protocols::prelude::RpcConfig;
use rust_decimal::Decimal;
use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;
use tokio::net::TcpListener;
use tower_http::{
    cors::{Any, CorsLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use tracing::{info, warn};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

/// Server configuration.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Host to bind to.
    pub host: String,
    /// Port to bind to.
    pub port: u16,
    /// RPC configuration.
    pub rpc_config: RpcConfig,
    /// API configuration.
    pub api_config: ApiConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8080,
            rpc_config: RpcConfig::default(),
            api_config: ApiConfig::default(),
        }
    }
}

impl ServerConfig {
    /// Loads the configuration from environment variables.
    ///
    /// # Errors
    /// Returns an error if a variable is malformed or authentication is not safe.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Loads the configuration from a variable lookup. Empty values count as unset.
    ///
    /// # Errors
    /// Returns an error if a variable is malformed or authentication is not safe.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |name: &str| get(name).filter(|v| !v.trim().is_empty());
        let default = Self::default();
        let api = default.api_config;

        let mut rpc_config = default.rpc_config;
        if let Some(url) = get("SOLANA_RPC_URL") {
            rpc_config.primary_url = url;
        }
        rpc_config.fallback_urls = parse_list(get("SOLANA_RPC_BACKUP_URLS"));

        let auth = AuthConfig {
            jwt_secret: get("JWT_SECRET"),
            api_keys: AuthConfig::parse_api_keys(&get("API_KEYS").unwrap_or_default())?,
            require_auth: parse_var(&get, "API_REQUIRE_AUTH", api.auth.require_auth)?,
            token_expiry_secs: parse_var(&get, "JWT_EXPIRY_SECS", api.auth.token_expiry_secs)?,
        };
        auth.validate()?;

        Ok(Self {
            host: get("API_HOST").unwrap_or(default.host),
            port: parse_var(&get, "API_PORT", default.port)?,
            rpc_config,
            api_config: ApiConfig {
                auth,
                cors_origins: parse_list(get("API_CORS_ORIGINS")),
                cors_allow_all: parse_var(&get, "API_CORS_ALLOW_ALL", api.cors_allow_all)?,
                request_timeout_secs: parse_var(
                    &get,
                    "API_REQUEST_TIMEOUT_SECS",
                    api.request_timeout_secs,
                )?,
                rate_limit_per_minute: parse_var(
                    &get,
                    "API_RATE_LIMIT_RPM",
                    api.rate_limit_per_minute,
                )?,
                trust_proxy: parse_var(&get, "API_TRUST_PROXY", api.trust_proxy)?,
                dry_run: parse_var(&get, "DRY_RUN", api.dry_run)?,
                tracking: tracking_from_vars(&get)?,
            },
        })
    }
}

/// Loads the tracking configuration.
fn tracking_from_vars(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<TrackingConfig> {
    let wallets = parse_list(get("TRACKED_WALLETS"))
        .iter()
        .map(|w| {
            w.parse()
                .map_err(|_| anyhow::anyhow!("TRACKED_WALLETS has an invalid address: {w}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    let default = MonitorConfig::default();
    let il_enabled = parse_var(get, "ALERT_ON_IL_THRESHOLD", true)?;
    let il_percent = |name: &str, default: Option<Decimal>| -> anyhow::Result<Option<Decimal>> {
        let default = default.unwrap_or_default() * Decimal::ONE_HUNDRED;
        let percent = parse_var(get, name, default)?;
        Ok((il_enabled && percent > Decimal::ZERO).then(|| percent / Decimal::ONE_HUNDRED))
    };

    let telegram = match (get("TELEGRAM_BOT_TOKEN"), get("TELEGRAM_CHAT_ID")) {
        (Some(token), Some(chat)) => Some((token, chat)),
        (None, None) => None,
        _ => anyhow::bail!("TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID must be set together"),
    };

    Ok(TrackingConfig {
        wallets,
        monitor: MonitorConfig {
            poll_interval_secs: parse_var(
                get,
                "MONITOR_INTERVAL_SECS",
                default.poll_interval_secs,
            )?,
            alerts_enabled: default.alerts_enabled,
            il_warning_threshold: il_percent(
                "ALERT_IL_THRESHOLD_PCT",
                default.il_warning_threshold,
            )?,
            il_critical_threshold: il_percent(
                "ALERT_IL_CRITICAL_PCT",
                default.il_critical_threshold,
            )?,
            range_exit_alert: parse_var(get, "ALERT_ON_OUT_OF_RANGE", default.range_exit_alert)?,
            pending_fees_alert_usd: Some(parse_var(get, "ALERT_PENDING_FEES_USD", Decimal::ZERO)?)
                .filter(|usd| *usd > Decimal::ZERO),
        },
        jupiter_api_key: get("JUPITER_API_KEY"),
        jupiter_api_url: get("JUPITER_API_URL"),
        telegram,
        discord_webhook_url: get("DISCORD_WEBHOOK_URL"),
        webhook_url: get("WEBHOOK_URL"),
    })
}

/// Splits a comma separated value, ignoring empty items.
fn parse_list(value: Option<String>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(String::from)
        .collect()
}

/// Parses a variable, falling back to `default` only when it is unset.
fn parse_var<T: FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
) -> anyhow::Result<T> {
    match get(name) {
        Some(value) => value
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("{name} has an invalid value")),
        None => Ok(default),
    }
}

/// API server.
pub struct ApiServer {
    /// Server configuration.
    config: ServerConfig,
    /// Application state.
    state: AppState,
}

impl ApiServer {
    /// Creates a new API server.
    ///
    /// # Errors
    /// Returns an error if the authentication configuration is not safe.
    pub fn new(config: ServerConfig) -> anyhow::Result<Self> {
        config.api_config.auth.validate()?;
        let state = AppState::new(config.rpc_config.clone(), config.api_config.clone());
        Ok(Self { config, state })
    }

    /// Gets the application state.
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Builds the router with all middleware.
    ///
    /// # Errors
    /// Returns an error if a CORS origin is malformed.
    pub fn build_router(&self) -> anyhow::Result<Router> {
        let api = &self.config.api_config;

        let mut router = create_versioned_router(self.state.clone())
            .merge(SwaggerUi::new("/docs").url("/api-docs/openapi.json", ApiDoc::openapi()))
            .layer(middleware::from_fn_with_state(
                RateLimit {
                    limiter: RateLimiter::new(api.rate_limit_per_minute),
                    trust_proxy: api.trust_proxy,
                },
                rate_limit,
            ))
            .layer(middleware::from_fn(request_logging));

        if let Some(cors) = cors_layer(api)? {
            router = router.layer(cors);
        }

        // Add timeout
        #[allow(deprecated)]
        {
            router = router.layer(TimeoutLayer::new(Duration::from_secs(
                api.request_timeout_secs,
            )));
        }

        // Add tracing
        Ok(router.layer(TraceLayer::new_for_http()))
    }

    /// Starts the server.
    pub async fn run(self) -> anyhow::Result<()> {
        self.run_with_shutdown(std::future::pending()).await
    }

    /// Starts the server with graceful shutdown.
    pub async fn run_with_shutdown(
        self,
        shutdown_signal: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> anyhow::Result<()> {
        init_start_time();

        if !self.config.api_config.auth.require_auth {
            warn!("Authentication is disabled: anyone who can reach this port has full access");
        }

        let router = self.build_router()?;
        let monitor = self.state.monitor.clone();
        let breaker = self.state.circuit_breaker.clone();
        let listener = TcpListener::bind((self.config.host.as_str(), self.config.port)).await?;

        info!(address = %listener.local_addr()?, "Starting API server");

        let tracking = if monitor.wallets().is_empty() {
            warn!("TRACKED_WALLETS is not set: no position will be tracked");
            None
        } else {
            Some(tokio::spawn(async move { monitor.run(&breaker).await }))
        };

        let served = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal)
        .await;

        if let Some(task) = tracking {
            task.abort();
        }
        served?;

        info!("API server stopped");

        Ok(())
    }
}

/// Builds the CORS layer, if any cross origin access is allowed.
fn cors_layer(config: &ApiConfig) -> anyhow::Result<Option<CorsLayer>> {
    if config.cors_allow_all {
        return Ok(Some(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        ));
    }
    if config.cors_origins.is_empty() {
        return Ok(None);
    }

    let origins = config
        .cors_origins
        .iter()
        .map(|o| HeaderValue::from_str(o).with_context(|| format!("Invalid CORS origin: {o}")))
        .collect::<anyhow::Result<Vec<_>>>()?;

    Ok(Some(
        CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                HeaderName::from_static("x-api-key"),
            ]),
    ))
}

/// Creates a shutdown signal that listens for Ctrl+C.
pub async fn shutdown_signal() {
    tokio::signal::ctrl_c()
        .await
        .expect("Failed to install Ctrl+C handler");
    info!("Shutdown signal received");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthState;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";
    const KEYS: &str = "reader-key-000000,trader-key-000000:execute";

    fn config(vars: &[(&str, &str)]) -> anyhow::Result<ServerConfig> {
        ServerConfig::from_vars(|name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        })
    }

    fn router(vars: &[(&str, &str)]) -> Router {
        ApiServer::new(config(vars).unwrap())
            .unwrap()
            .build_router()
            .unwrap()
    }

    async fn status(
        router: &Router,
        method: &str,
        path: &str,
        header: Option<(&str, &str)>,
    ) -> StatusCode {
        let mut request = Request::builder().method(method).uri(path);
        if let Some((name, value)) = header {
            request = request.header(name, value);
        }
        router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[test]
    fn refuses_to_start_without_credentials() {
        assert!(config(&[]).is_err());
        assert!(config(&[("API_KEYS", ""), ("JWT_SECRET", " ")]).is_err());
        assert!(ApiServer::new(ServerConfig::default()).is_err());
        assert!(config(&[("API_REQUIRE_AUTH", "false")]).is_ok());
    }

    #[test]
    fn malformed_variables_are_errors() {
        for (name, value) in [
            ("API_REQUIRE_AUTH", "no"),
            ("DRY_RUN", "0"),
            ("API_PORT", "http"),
        ] {
            assert!(config(&[("API_KEYS", KEYS), (name, value)]).is_err());
        }
    }

    #[test]
    fn rpc_fallbacks_are_only_the_configured_ones() {
        let single = config(&[("API_KEYS", KEYS), ("SOLANA_RPC_URL", "https://a")]).unwrap();
        let several = config(&[
            ("API_KEYS", KEYS),
            ("SOLANA_RPC_URL", "https://a"),
            ("SOLANA_RPC_BACKUP_URLS", "https://b, https://c"),
        ])
        .unwrap();

        assert_eq!(single.rpc_config.all_endpoints(), ["https://a"]);
        assert_eq!(
            several.rpc_config.all_endpoints(),
            ["https://a", "https://b", "https://c"]
        );
    }

    #[test]
    fn tracking_is_read_from_the_environment() {
        let wallet = "So11111111111111111111111111111111111111112";
        let vars = [
            ("API_KEYS", KEYS),
            ("TRACKED_WALLETS", wallet),
            ("ALERT_IL_THRESHOLD_PCT", "2.0"),
            ("ALERT_PENDING_FEES_USD", "25"),
            ("TELEGRAM_BOT_TOKEN", "bot-secret"),
            ("TELEGRAM_CHAT_ID", "42"),
        ];
        let config = config(&vars).unwrap();
        let tracking = &config.api_config.tracking;

        assert_eq!(tracking.wallets[0].to_string(), wallet);
        assert_eq!(
            tracking.monitor.il_warning_threshold,
            Some(Decimal::new(2, 2))
        );
        assert_eq!(
            tracking.monitor.pending_fees_alert_usd,
            Some(Decimal::from(25))
        );
        assert!(!format!("{config:?}").contains("bot-secret"));
    }

    #[test]
    fn incomplete_tracking_is_an_error() {
        for (name, value) in [
            ("TRACKED_WALLETS", "not-a-wallet"),
            ("TELEGRAM_BOT_TOKEN", "bot-secret"),
        ] {
            assert!(config(&[("API_KEYS", KEYS), (name, value)]).is_err());
        }
    }

    #[test]
    fn dry_run_is_on_unless_disabled() {
        let on = config(&[("API_KEYS", KEYS)]).unwrap();
        let off = config(&[("API_KEYS", KEYS), ("DRY_RUN", "false")]).unwrap();

        assert!(ApiServer::new(on).unwrap().state().dry_run);
        assert!(!ApiServer::new(off).unwrap().state().dry_run);
    }

    #[tokio::test]
    async fn only_health_probes_are_public() {
        let router = router(&[("API_KEYS", KEYS)]);

        assert_eq!(
            status(&router, "GET", "/api/v1/health/live", None).await,
            StatusCode::OK
        );
        for (method, path) in [
            ("GET", "/api/v1/metrics"),
            ("GET", "/api/v1/positions"),
            ("GET", "/api/v1/ws/positions"),
            ("POST", "/api/v1/strategies"),
            ("DELETE", "/api/v1/positions/abc"),
        ] {
            assert_eq!(
                status(&router, method, path, None).await,
                StatusCode::UNAUTHORIZED,
                "{method} {path}"
            );
        }
    }

    #[tokio::test]
    async fn api_key_roles_are_enforced() {
        let router = router(&[("API_KEYS", KEYS)]);
        let reader = Some(("X-API-Key", "reader-key-000000"));
        let trader = Some(("X-API-Key", "trader-key-000000"));
        let start = "/api/v1/strategies/missing/start";

        assert_eq!(
            status(&router, "GET", "/api/v1/strategies", reader).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&router, "POST", start, reader).await,
            StatusCode::FORBIDDEN
        );
        // Authorized: the handler answers that the strategy does not exist
        assert_eq!(
            status(&router, "POST", start, trader).await,
            StatusCode::NOT_FOUND
        );
        let wrong = Some(("X-API-Key", "wrong-key-0000000"));
        assert_eq!(
            status(&router, "GET", "/api/v1/strategies", wrong).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn jwt_and_websocket_credentials_work() {
        let config = config(&[("JWT_SECRET", SECRET), ("API_KEYS", KEYS)]).unwrap();
        let token = AuthState::new(config.api_config.auth.clone())
            .create_token("user", vec!["read_only".into()])
            .unwrap();
        let router = ApiServer::new(config).unwrap().build_router().unwrap();

        for (name, value) in [
            ("Authorization", format!("Bearer {token}")),
            (
                "Sec-WebSocket-Protocol",
                format!("clmm.v1, clmm.auth.{token}"),
            ),
            (
                "Sec-WebSocket-Protocol",
                "clmm.v1, clmm.auth.reader-key-000000".to_string(),
            ),
        ] {
            assert_eq!(
                status(
                    &router,
                    "GET",
                    "/api/v1/strategies",
                    Some((name, value.as_str()))
                )
                .await,
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn rate_limit_is_mounted() {
        let router = router(&[("API_KEYS", KEYS), ("API_RATE_LIMIT_RPM", "2")]);
        let path = "/api/v1/health/live";

        assert_eq!(status(&router, "GET", path, None).await, StatusCode::OK);
        assert_eq!(status(&router, "GET", path, None).await, StatusCode::OK);
        assert_eq!(
            status(&router, "GET", path, None).await,
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    #[tokio::test]
    async fn cors_only_allows_configured_origins() {
        let router = router(&[
            ("API_KEYS", KEYS),
            ("API_CORS_ORIGINS", "https://app.example"),
        ]);

        for (origin, allowed) in [
            ("https://app.example", true),
            ("https://evil.example", false),
        ] {
            let request = Request::builder()
                .uri("/api/v1/health/live")
                .header("Origin", origin)
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            let header = response.headers().get("access-control-allow-origin");
            assert_eq!(header.is_some_and(|h| h == origin), allowed, "{origin}");
        }
    }
}
