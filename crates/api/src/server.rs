//! Server configuration and startup.

use crate::auth::AuthConfig;
use crate::handlers::health::init_start_time;
use crate::middleware::{RateLimit, RateLimiter, rate_limit, request_logging};
use crate::openapi::ApiDoc;
use crate::routes::create_versioned_router;
use crate::state::{ApiConfig, AppState, ExecutionConfig};
use crate::tracking::TrackingConfig;
use anyhow::Context;
use axum::{
    Router,
    http::{HeaderName, HeaderValue, Method, header},
    middleware,
};
use clmm_lp_data::prelude::Database;
use clmm_lp_execution::prelude::{AccountListener, MonitorConfig, OperationLimits, Wallet};
use clmm_lp_protocols::prelude::{CommitmentLevel, RpcConfig};
use rust_decimal::Decimal;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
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

/// Connection to PostgreSQL.
#[derive(Clone)]
pub struct DatabaseConfig {
    /// URL, with the password.
    pub url: String,
    /// Maximum number of connections.
    pub pool_size: u32,
}

impl fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("pool_size", &self.pool_size)
            .finish_non_exhaustive()
    }
}

/// Server configuration.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Host to bind to.
    pub host: String,
    /// Port to bind to.
    pub port: u16,
    /// RPC configuration.
    pub rpc_config: RpcConfig,
    /// Database. Without one, the strategies are lost when the server stops.
    pub database: Option<DatabaseConfig>,
    /// API configuration.
    pub api_config: ApiConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8080,
            rpc_config: RpcConfig::default(),
            database: None,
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
        rpc_config.timeout = Duration::from_secs(parse_var(
            &get,
            "SOLANA_RPC_TIMEOUT_SECS",
            rpc_config.timeout.as_secs(),
        )?);
        rpc_config.max_retries = parse_var(&get, "SOLANA_RPC_MAX_RETRIES", rpc_config.max_retries)?;
        rpc_config.commitment = match get("SOLANA_COMMITMENT").as_deref() {
            None | Some("confirmed") => CommitmentLevel::Confirmed,
            Some("processed") => CommitmentLevel::Processed,
            Some("finalized") => CommitmentLevel::Finalized,
            Some(_) => anyhow::bail!("SOLANA_COMMITMENT has an invalid value"),
        };

        let pool_size = parse_var(&get, "DATABASE_POOL_SIZE", 10)?;
        // The leader lock always takes one of them
        anyhow::ensure!(pool_size >= 2, "DATABASE_POOL_SIZE must be 2 at least");
        let database = get("DATABASE_URL").map(|url| DatabaseConfig { url, pool_size });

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
            database,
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
                execution: execution_from_vars(&get)?,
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
        websocket_url: get("SOLANA_WS_URL"),
    })
}

/// Loads the limits of the operations.
fn execution_from_vars(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<ExecutionConfig> {
    let default = ExecutionConfig::default();
    let limits = OperationLimits {
        max_operation_usd: parse_var(get, "MAX_OPERATION_USD", default.limits.max_operation_usd)?,
        max_slippage_bps: parse_var(get, "MAX_SLIPPAGE_BPS", default.limits.max_slippage_bps)?,
        ..default.limits
    };
    // 10%: more than this is never what was meant
    anyhow::ensure!(
        (1..=1_000).contains(&limits.max_slippage_bps),
        "MAX_SLIPPAGE_BPS must be between 1 and 1000"
    );
    Ok(ExecutionConfig {
        wallet_path: get("WALLET_PATH").map(PathBuf::from),
        limits,
        max_priority_fee_lamports: parse_var(
            get,
            "MAX_PRIORITY_FEE_LAMPORTS",
            default.max_priority_fee_lamports,
        )?,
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
    /// Creates a new API server that keeps the strategies in memory.
    ///
    /// # Errors
    /// Returns an error if the authentication configuration is not safe, or if
    /// there is a database: use [`Self::connect`].
    pub fn new(config: ServerConfig) -> anyhow::Result<Self> {
        anyhow::ensure!(config.database.is_none(), "The database is not connected");
        Self::with_database(config, None)
    }

    /// Creates a new API server, connected to its database if there is one. It
    /// also updates the tables.
    ///
    /// # Errors
    /// Returns an error if the authentication configuration is not safe, or if
    /// the database is not available.
    pub async fn connect(config: ServerConfig) -> anyhow::Result<Self> {
        let database = match &config.database {
            Some(settings) => {
                let database = Database::connect_with(&settings.url, settings.pool_size)
                    .await
                    .context("Cannot connect to the database")?;
                database
                    .migrate()
                    .await
                    .context("Cannot update the database tables")?;
                Some(database)
            }
            None => {
                warn!(
                    "DATABASE_URL is not set: strategies are lost on restart, \
                     and there must be only one replica"
                );
                None
            }
        };
        Self::with_database(config, database)
    }

    fn with_database(config: ServerConfig, database: Option<Database>) -> anyhow::Result<Self> {
        let api = &config.api_config;
        api.auth.validate()?;
        // In dry run the keys are not even read
        let wallet = if api.dry_run {
            None
        } else {
            anyhow::ensure!(
                database.is_some(),
                "DRY_RUN=false needs DATABASE_URL: a restart would forget operations half done"
            );
            let path = api.execution.wallet_path.as_ref();
            let path = path.context("DRY_RUN=false needs WALLET_PATH")?;
            Some(Wallet::from_file(path, "main").context("Cannot load the wallet")?)
        };
        let state = AppState::new(config.rpc_config.clone(), api.clone(), database, wallet);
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
            .layer(middleware::from_fn_with_state(
                self.state.http_metrics.clone(),
                request_logging,
            ));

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
        if let Some(wallet) = self.state.operator.wallet() {
            warn!(wallet = %wallet, "Dry run is off: operations use real funds");
        }
        let monitor = self.state.monitor.clone();
        let breaker = self.state.circuit_breaker.clone();
        let listener = TcpListener::bind((self.config.host.as_str(), self.config.port)).await?;

        info!(address = %listener.local_addr()?, "Starting API server");

        let supervisor = self.state.supervisor.clone();
        // Before tracking, that depends on the role of this replica
        supervisor.sync().await;
        let supervision = tokio::spawn({
            let supervisor = supervisor.clone();
            async move { supervisor.run().await }
        });

        let tracking = if monitor.wallets().is_empty() {
            warn!("TRACKED_WALLETS is not set: no position will be tracked");
            None
        } else {
            let url = self.config.api_config.tracking.websocket_url.clone();
            let listener =
                AccountListener::new(url.unwrap_or_else(|| self.state.provider.websocket_url()));
            let follower = monitor.clone();
            Some([
                tokio::spawn(async move { monitor.run(&breaker).await }),
                tokio::spawn(async move { follower.follow(&listener).await }),
            ])
        };

        let recording = self.state.liquidity.clone();
        let recording = recording.map(|r| tokio::spawn(async move { r.run().await }));

        let served = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal)
        .await;

        for task in tracking.into_iter().flatten().chain(recording) {
            task.abort();
        }
        supervision.abort();
        let _ = supervision.await;
        supervisor.shutdown().await;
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

/// Waits for Ctrl+C or, in Unix, for the SIGTERM of Docker and others.
pub async fn shutdown_signal() {
    let interrupt = async {
        tokio::signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("Failed to install the SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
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
            ("SOLANA_COMMITMENT", "max"),
            ("DATABASE_POOL_SIZE", "1"),
            ("MAX_SLIPPAGE_BPS", "5000"),
            ("MAX_OPERATION_USD", "all"),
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
        // Nothing executes without a wallet, and somewhere to save the operations
        assert!(!off.api_config.dry_run);
        let error = ApiServer::new(off).err().unwrap();
        assert!(error.to_string().contains("DATABASE_URL"));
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
            ("POST", "/api/v1/positions/close-all"),
            ("GET", "/api/v1/operations"),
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

    /// Sends a request as a trader and returns the status and the JSON answer.
    async fn send(
        router: &Router,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header("X-API-Key", "trader-key-000000")
            .header("Content-Type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    #[tokio::test]
    async fn strategies_follow_their_life_cycle() {
        let server = ApiServer::new(config(&[("API_KEYS", KEYS)]).unwrap()).unwrap();
        let router = server.build_router().unwrap();
        let supervisor = &server.state().supervisor;
        let mut settings = serde_json::json!({
            "name": "First",
            "pool_address": "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
            "strategy_type": "threshold",
            "parameters": {"rebalance_threshold_pct": "2.5"},
        });

        let (status, first) = send(&router, "POST", "/strategies", Some(&settings)).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(first["running"], false);
        assert_eq!(first["dry_run"], true);
        assert_eq!(first["parameters"]["rebalance_threshold_pct"], "2.5");
        let first = format!("/strategies/{}", first["id"].as_str().unwrap());

        let start = format!("{first}/start");
        assert_eq!(send(&router, "POST", &start, None).await.0, StatusCode::OK);
        assert_eq!(
            send(&router, "POST", &start, None).await.0,
            StatusCode::CONFLICT
        );
        supervisor.sync().await;
        assert_eq!(supervisor.running().await, 1);

        let (_, performance) = send(&router, "GET", &format!("{first}/performance"), None).await;
        assert_eq!(performance["total_pnl_usd"], "0");
        for list in ["results", "decisions"] {
            let (status, body) = send(&router, "GET", &format!("{first}/{list}"), None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(body[list], serde_json::json!([]));
        }
        let retry = format!("/operations/{}/retry", uuid::Uuid::new_v4());
        assert_eq!(
            send(&router, "POST", &retry, None).await.0,
            StatusCode::NOT_FOUND
        );

        // Two strategies must not fight for the positions of a pool
        settings["name"] = "Second".into();
        let (_, second) = send(&router, "POST", "/strategies", Some(&settings)).await;
        let start = format!("/strategies/{}/start", second["id"].as_str().unwrap());
        assert_eq!(
            send(&router, "POST", &start, None).await.0,
            StatusCode::CONFLICT
        );

        // Deleting also stops
        assert_eq!(
            send(&router, "DELETE", &first, None).await.0,
            StatusCode::OK
        );
        while supervisor.running().await > 0 {
            supervisor.sync().await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            send(&router, "GET", &first, None).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(send(&router, "POST", &start, None).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn wrong_requests_are_rejected() {
        let router = router(&[("API_KEYS", KEYS)]);
        let strategy = serde_json::json!({
            "name": "Test", "pool_address": "pool", "strategy_type": "threshold",
        });
        let simulation = |start: &str, lower: i32| {
            serde_json::json!({
                "pool_address": "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
                "tick_lower": lower, "tick_upper": 100, "initial_capital": "1000",
                "start_date": start, "end_date": "2026-01-31",
            })
        };

        for (path, body) in [
            ("/strategies", strategy),
            ("/analytics/simulate", simulation("2026-02-01", 0)),
            ("/analytics/simulate", simulation("2020-01-01", 0)),
            ("/analytics/simulate", simulation("2026-01-01", 100)),
        ] {
            let (status, answer) = send(&router, "POST", path, Some(&body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(answer["code"], "VALIDATION_ERROR", "{body}");
        }
    }

    #[test]
    fn the_database_password_is_not_logged() {
        let config = config(&[
            ("API_KEYS", KEYS),
            ("DATABASE_URL", "postgres://user:hunter2@host/db"),
        ])
        .unwrap();

        assert!(!format!("{config:?}").contains("hunter2"));
        // The strategies would be lost without a warning
        assert!(ApiServer::new(config).is_err());
    }

    #[tokio::test]
    async fn metrics_count_requests_by_route() {
        let router = router(&[("API_KEYS", KEYS)]);
        for id in ["a", "b"] {
            send(&router, "GET", &format!("/strategies/{id}"), None).await;
        }

        let request = Request::builder()
            .uri("/api/v1/metrics")
            .header("X-API-Key", "reader-key-000000")
            .body(Body::empty())
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();

        let line =
            r#"http_requests_total{method="GET",handler="/api/v1/strategies/{id}",status="404"} 2"#;
        assert!(text.contains(line), "{text}");
        assert!(text.contains("clmm_positions_total 0"));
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
