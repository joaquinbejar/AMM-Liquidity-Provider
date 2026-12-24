//! Application state shared across handlers.

use crate::auth::AuthConfig;
use crate::metrics::HttpMetrics;
use crate::pool_directory::PoolDirectory;
use crate::store::{DatabaseBaselines, StrategyStore};
use crate::supervisor::Supervisor;
use crate::tracking::{TrackingConfig, build_monitor};
use clmm_lp_data::prelude::{Database, GeckoTerminalProvider};
use clmm_lp_execution::prelude::{
    CircuitBreaker, LifecycleTracker, PositionMonitor, TransactionConfig, TransactionManager,
};
use clmm_lp_protocols::prelude::{RpcConfig, RpcProvider};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, broadcast};
use tokio::time::timeout;

/// Application state shared across all handlers.
#[derive(Clone)]
pub struct AppState {
    /// RPC provider.
    pub provider: Arc<RpcProvider>,
    /// Position monitor.
    pub monitor: Arc<PositionMonitor>,
    /// Transaction manager.
    pub tx_manager: Arc<TransactionManager>,
    /// Circuit breaker.
    pub circuit_breaker: Arc<CircuitBreaker>,
    /// Lifecycle tracker.
    pub lifecycle: Arc<LifecycleTracker>,
    /// Strategies.
    pub strategies: Arc<StrategyStore>,
    /// Runs the strategies.
    pub supervisor: Arc<Supervisor>,
    /// Statistics of the pools.
    pub pools: Arc<PoolDirectory>,
    /// Price history of the pools.
    pub history: Arc<GeckoTerminalProvider>,
    /// Counters of the HTTP requests.
    pub http_metrics: Arc<HttpMetrics>,
    /// WebSocket broadcast channel for position updates.
    pub position_updates: broadcast::Sender<PositionUpdate>,
    /// WebSocket broadcast channel for alerts.
    pub alert_updates: broadcast::Sender<AlertUpdate>,
    /// API configuration.
    pub config: ApiConfig,
    /// Whether in dry-run mode.
    pub dry_run: bool,
    /// Last check of the RPC.
    rpc_check: Arc<Mutex<Option<(Instant, bool)>>>,
}

impl AppState {
    /// Creates a new application state. Without a database, the strategies are
    /// kept in memory.
    pub fn new(rpc_config: RpcConfig, api_config: ApiConfig, database: Option<Database>) -> Self {
        let provider = Arc::new(RpcProvider::new(rpc_config));
        let tx_manager = Arc::new(TransactionManager::new(
            provider.clone(),
            TransactionConfig::default(),
        ));
        let circuit_breaker = Arc::new(CircuitBreaker::default());
        let lifecycle = Arc::new(LifecycleTracker::new());
        // Nobody leads until the supervisor checks it
        let leader = Arc::new(AtomicBool::new(false));

        let (position_tx, _) = broadcast::channel(1000);
        let (alert_tx, _) = broadcast::channel(1000);
        let mut monitor = build_monitor(
            provider.clone(),
            &api_config.tracking,
            position_tx.clone(),
            alert_tx.clone(),
        )
        .with_leader_flag(leader.clone());
        if let Some(database) = &database {
            monitor = monitor.with_baselines(Arc::new(DatabaseBaselines(database.baselines())));
        }
        let monitor = Arc::new(monitor);

        let dry_run = api_config.dry_run;
        let strategies = Arc::new(StrategyStore::new(database));
        let supervisor = Arc::new(Supervisor::new(
            strategies.clone(),
            provider.clone(),
            monitor.clone(),
            tx_manager.clone(),
            lifecycle.clone(),
            alert_tx.clone(),
            dry_run,
            leader,
        ));

        Self {
            provider,
            monitor,
            tx_manager,
            circuit_breaker,
            lifecycle,
            strategies,
            supervisor,
            pools: Arc::default(),
            history: Arc::new(GeckoTerminalProvider::new()),
            http_metrics: Arc::default(),
            position_updates: position_tx,
            alert_updates: alert_tx,
            config: api_config,
            dry_run,
            rpc_check: Arc::default(),
        }
    }

    /// Whether the RPC answers. The probes are public, so the answer is kept for
    /// a while: they must not spend the quota of the RPC.
    pub async fn is_rpc_healthy(&self) -> bool {
        const TTL: Duration = Duration::from_secs(10);
        const LIMIT: Duration = Duration::from_secs(5);

        let mut check = self.rpc_check.lock().await;
        if let Some((time, healthy)) = *check
            && time.elapsed() < TTL
        {
            return healthy;
        }
        let healthy = matches!(timeout(LIMIT, self.provider.get_slot()).await, Ok(Ok(_)));
        *check = Some((Instant::now(), healthy));
        healthy
    }

    /// Broadcasts a position update.
    pub fn broadcast_position_update(&self, update: PositionUpdate) {
        let _ = self.position_updates.send(update);
    }

    /// Broadcasts an alert update.
    pub fn broadcast_alert(&self, alert: AlertUpdate) {
        let _ = self.alert_updates.send(alert);
    }

    /// Subscribes to position updates.
    pub fn subscribe_positions(&self) -> broadcast::Receiver<PositionUpdate> {
        self.position_updates.subscribe()
    }

    /// Subscribes to alert updates.
    pub fn subscribe_alerts(&self) -> broadcast::Receiver<AlertUpdate> {
        self.alert_updates.subscribe()
    }
}

/// API configuration.
#[derive(Debug, Clone)]
pub struct ApiConfig {
    /// Authentication configuration.
    pub auth: AuthConfig,
    /// Origins allowed by CORS. Empty means same origin only.
    pub cors_origins: Vec<String>,
    /// Whether to allow any CORS origin. Only for local development.
    pub cors_allow_all: bool,
    /// Request timeout in seconds.
    pub request_timeout_secs: u64,
    /// Rate limit per minute and client.
    pub rate_limit_per_minute: u32,
    /// Whether to identify clients by `X-Real-IP`, set by a trusted proxy.
    pub trust_proxy: bool,
    /// Whether operations are only simulated.
    pub dry_run: bool,
    /// Wallet tracking.
    pub tracking: TrackingConfig,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            auth: AuthConfig::default(),
            cors_origins: vec![],
            cors_allow_all: false,
            request_timeout_secs: 30,
            rate_limit_per_minute: 100,
            trust_proxy: false,
            dry_run: true,
            tracking: TrackingConfig::default(),
        }
    }
}

/// Position update for WebSocket broadcast.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PositionUpdate {
    /// Update type.
    pub update_type: String,
    /// Position address.
    pub position_address: String,
    /// Timestamp.
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// Update data.
    pub data: serde_json::Value,
}

/// Alert update for WebSocket broadcast.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AlertUpdate {
    /// Alert level.
    pub level: String,
    /// Alert message.
    pub message: String,
    /// Timestamp.
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// Related position (if any).
    pub position_address: Option<String>,
}

impl AlertUpdate {
    /// Creates an informative alert about the server.
    pub fn info(message: String) -> Self {
        Self {
            level: "info".to_string(),
            message,
            timestamp: chrono::Utc::now(),
            position_address: None,
        }
    }
}
