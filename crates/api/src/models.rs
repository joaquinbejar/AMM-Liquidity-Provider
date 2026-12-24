//! API request and response models.

use clmm_lp_execution::prelude::{MonitoredPosition, PositionPnL};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

// ============================================================================
// Position Models
// ============================================================================

/// Request to open a new position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenPositionRequest {
    /// Pool address.
    pub pool_address: String,
    /// Lower tick of the range.
    pub tick_lower: i32,
    /// Upper tick of the range.
    pub tick_upper: i32,
    /// Amount of token A to deposit.
    pub amount_a: u64,
    /// Amount of token B to deposit.
    pub amount_b: u64,
    /// Slippage tolerance in basis points.
    #[serde(default = "default_slippage")]
    pub slippage_tolerance_bps: u16,
}

fn default_slippage() -> u16 {
    50
}

/// Request to rebalance a position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RebalanceRequest {
    /// New lower tick.
    pub new_tick_lower: i32,
    /// New upper tick.
    pub new_tick_upper: i32,
    /// Slippage tolerance in basis points.
    #[serde(default = "default_slippage")]
    pub slippage_tolerance_bps: u16,
}

/// Position response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PositionResponse {
    /// Position address.
    pub address: String,
    /// Pool address.
    pub pool_address: String,
    /// Wallet that holds the position NFT, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Lower tick.
    pub tick_lower: i32,
    /// Upper tick.
    pub tick_upper: i32,
    /// Liquidity amount.
    pub liquidity: String,
    /// Whether position is in range.
    pub in_range: bool,
    /// Current value in USD, without fees. Missing until there are prices.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub value_usd: Option<Decimal>,
    /// PnL details. Missing until there are prices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl: Option<PnLResponse>,
    /// Position status.
    pub status: PositionStatus,
    /// Created timestamp.
    #[schema(value_type = Option<String>)]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// PnL response. It counts from `tracked_since`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PnLResponse {
    /// Start of the PnL: when tracking began, or the last liquidity change.
    #[schema(value_type = Option<String>)]
    pub tracked_since: Option<chrono::DateTime<chrono::Utc>>,
    /// Time of the prices used.
    #[schema(value_type = Option<String>)]
    pub valued_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Value in USD at `tracked_since`.
    #[schema(value_type = String)]
    pub entry_value_usd: Decimal,
    /// Unrealized PnL in USD, without fees.
    #[schema(value_type = String)]
    pub unrealized_pnl_usd: Decimal,
    /// Unrealized PnL percentage, without fees.
    #[schema(value_type = String)]
    pub unrealized_pnl_pct: Decimal,
    /// Uncollected fees (token A).
    pub pending_fees_a: u64,
    /// Uncollected fees (token B).
    pub pending_fees_b: u64,
    /// Uncollected fees in USD.
    #[schema(value_type = String)]
    pub pending_fees_usd: Decimal,
    /// Fees earned (token A).
    pub fees_earned_a: u64,
    /// Fees earned (token B).
    pub fees_earned_b: u64,
    /// Fees earned in USD.
    #[schema(value_type = String)]
    pub fees_earned_usd: Decimal,
    /// Impermanent loss percentage (-5 is a 5% loss).
    #[schema(value_type = String)]
    pub il_pct: Decimal,
    /// Net PnL in USD.
    #[schema(value_type = String)]
    pub net_pnl_usd: Decimal,
    /// Net PnL percentage.
    #[schema(value_type = String)]
    pub net_pnl_pct: Decimal,
}

impl PnLResponse {
    /// Converts a PnL, or `None` if the position was never valued.
    #[must_use]
    pub fn from_pnl(pnl: &PositionPnL) -> Option<Self> {
        pnl.valued_at?;
        let unrealized = pnl.current_value_usd - pnl.entry_value_usd;
        let unrealized_pct = unrealized
            .checked_div(pnl.entry_value_usd)
            .unwrap_or_default()
            * Decimal::ONE_HUNDRED;

        Some(Self {
            tracked_since: pnl.tracked_since,
            valued_at: pnl.valued_at,
            entry_value_usd: pnl.entry_value_usd,
            unrealized_pnl_usd: unrealized,
            unrealized_pnl_pct: unrealized_pct,
            pending_fees_a: pnl.pending_fees_a,
            pending_fees_b: pnl.pending_fees_b,
            pending_fees_usd: pnl.pending_fees_usd,
            fees_earned_a: pnl.fees_earned_a,
            fees_earned_b: pnl.fees_earned_b,
            fees_earned_usd: pnl.fees_usd,
            il_pct: pnl.il_pct * Decimal::ONE_HUNDRED,
            net_pnl_usd: pnl.net_pnl_usd,
            net_pnl_pct: pnl.net_pnl_pct,
        })
    }
}

impl From<&MonitoredPosition> for PositionResponse {
    fn from(position: &MonitoredPosition) -> Self {
        let pnl = PnLResponse::from_pnl(&position.pnl);
        Self {
            address: position.address.to_string(),
            pool_address: position.pool.to_string(),
            owner: position.on_chain.owner.map(|o| o.to_string()),
            tick_lower: position.on_chain.tick_lower,
            tick_upper: position.on_chain.tick_upper,
            liquidity: position.on_chain.liquidity.to_string(),
            in_range: position.in_range,
            value_usd: pnl.as_ref().map(|_| position.pnl.current_value_usd),
            pnl,
            status: if position.in_range {
                PositionStatus::Active
            } else {
                PositionStatus::OutOfRange
            },
            created_at: None,
        }
    }
}

/// Position status.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PositionStatus {
    /// Position is active.
    Active,
    /// Position is out of range.
    OutOfRange,
    /// Position is closed.
    Closed,
    /// Position is pending.
    Pending,
}

/// List positions response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListPositionsResponse {
    /// List of positions.
    pub positions: Vec<PositionResponse>,
    /// Total count.
    pub total: usize,
}

// ============================================================================
// Strategy Models
// ============================================================================

/// Request to create a strategy.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateStrategyRequest {
    /// Strategy name.
    pub name: String,
    /// Pool address.
    pub pool_address: String,
    /// Strategy type.
    pub strategy_type: StrategyType,
    /// Strategy parameters.
    pub parameters: StrategyParameters,
    /// Whether to auto-execute.
    #[serde(default)]
    pub auto_execute: bool,
    /// Whether to run in dry-run mode.
    #[serde(default)]
    pub dry_run: bool,
}

/// Strategy type.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrategyType {
    /// Static range strategy.
    StaticRange,
    /// Periodic rebalancing.
    Periodic,
    /// Threshold-based rebalancing.
    Threshold,
    /// IL limit strategy.
    IlLimit,
}

/// Strategy parameters.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyParameters {
    /// Tick range width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick_width: Option<i32>,
    /// Rebalance threshold percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub rebalance_threshold_pct: Option<Decimal>,
    /// Maximum IL percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub max_il_pct: Option<Decimal>,
    /// Evaluation interval in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eval_interval_secs: Option<u64>,
    /// Minimum rebalance interval in hours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_rebalance_interval_hours: Option<u64>,
}

/// Strategy response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyResponse {
    /// Strategy ID.
    pub id: String,
    /// Strategy name.
    pub name: String,
    /// Pool address.
    pub pool_address: String,
    /// Strategy type.
    pub strategy_type: StrategyType,
    /// Strategy parameters.
    pub parameters: StrategyParameters,
    /// Whether strategy is running.
    pub running: bool,
    /// Whether in dry-run mode.
    pub dry_run: bool,
    /// Created timestamp.
    #[schema(value_type = String)]
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Updated timestamp.
    #[schema(value_type = String)]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// List strategies response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListStrategiesResponse {
    /// List of strategies.
    pub strategies: Vec<StrategyResponse>,
    /// Total count.
    pub total: usize,
}

/// Strategy performance response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyPerformanceResponse {
    /// Strategy ID.
    pub strategy_id: String,
    /// Total PnL in USD.
    #[schema(value_type = String)]
    pub total_pnl_usd: Decimal,
    /// Total PnL percentage.
    #[schema(value_type = String)]
    pub total_pnl_pct: Decimal,
    /// Total fees earned in USD.
    #[schema(value_type = String)]
    pub total_fees_usd: Decimal,
    /// Total IL percentage.
    #[schema(value_type = String)]
    pub total_il_pct: Decimal,
    /// Number of rebalances.
    pub rebalance_count: u32,
    /// Total transaction costs in lamports.
    pub total_tx_costs_lamports: u64,
    /// Win rate percentage.
    #[schema(value_type = String)]
    pub win_rate_pct: Decimal,
}

// ============================================================================
// Pool Models
// ============================================================================

/// Pool response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PoolResponse {
    /// Pool address.
    pub address: String,
    /// Protocol name.
    pub protocol: String,
    /// Token A mint.
    pub token_mint_a: String,
    /// Token B mint.
    pub token_mint_b: String,
    /// Current tick.
    pub current_tick: i32,
    /// Tick spacing.
    pub tick_spacing: i32,
    /// Current price.
    #[schema(value_type = String)]
    pub price: Decimal,
    /// Total liquidity.
    pub liquidity: String,
    /// Fee rate in basis points. It can be fractional.
    #[schema(value_type = String)]
    pub fee_rate_bps: Decimal,
    /// 24h volume in USD.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub volume_24h_usd: Option<Decimal>,
    /// TVL in USD.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub tvl_usd: Option<Decimal>,
    /// APY estimate.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub apy_estimate: Option<Decimal>,
}

/// List pools response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListPoolsResponse {
    /// List of pools.
    pub pools: Vec<PoolResponse>,
    /// Total count.
    pub total: usize,
}

/// Pool state response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PoolStateResponse {
    /// Pool address.
    pub address: String,
    /// Current tick.
    pub current_tick: i32,
    /// Sqrt price X64.
    pub sqrt_price: String,
    /// Current price.
    #[schema(value_type = String)]
    pub price: Decimal,
    /// Total liquidity.
    pub liquidity: String,
    /// Fee growth global A.
    pub fee_growth_global_a: String,
    /// Fee growth global B.
    pub fee_growth_global_b: String,
    /// Timestamp.
    #[schema(value_type = String)]
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

// ============================================================================
// Analytics Models
// ============================================================================

/// Portfolio analytics response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortfolioAnalyticsResponse {
    /// Total value in USD.
    #[schema(value_type = String)]
    pub total_value_usd: Decimal,
    /// Total PnL in USD.
    #[schema(value_type = String)]
    pub total_pnl_usd: Decimal,
    /// Total PnL percentage.
    #[schema(value_type = String)]
    pub total_pnl_pct: Decimal,
    /// Total fees earned in USD.
    #[schema(value_type = String)]
    pub total_fees_usd: Decimal,
    /// Total IL percentage.
    #[schema(value_type = String)]
    pub total_il_pct: Decimal,
    /// Number of active positions.
    pub active_positions: u32,
    /// Positions without prices, not included in the totals.
    pub unvalued_positions: u32,
    /// Number of positions in range.
    pub positions_in_range: u32,
    /// Best performing position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_position: Option<String>,
    /// Worst performing position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worst_position: Option<String>,
}

/// Simulation request.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationRequest {
    /// Pool address.
    pub pool_address: String,
    /// Lower tick.
    pub tick_lower: i32,
    /// Upper tick.
    pub tick_upper: i32,
    /// Initial capital in USD.
    #[schema(value_type = String)]
    pub initial_capital_usd: Decimal,
    /// Start date.
    #[schema(value_type = String)]
    pub start_date: chrono::NaiveDate,
    /// End date.
    #[schema(value_type = String)]
    pub end_date: chrono::NaiveDate,
    /// Strategy type.
    #[serde(default)]
    pub strategy_type: Option<StrategyType>,
}

/// Simulation response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationResponse {
    /// Simulation ID.
    pub id: String,
    /// Pool address.
    pub pool_address: String,
    /// Tick range.
    pub tick_lower: i32,
    /// Tick range.
    pub tick_upper: i32,
    /// Initial capital.
    #[schema(value_type = String)]
    pub initial_capital_usd: Decimal,
    /// Final value.
    #[schema(value_type = String)]
    pub final_value_usd: Decimal,
    /// Total return percentage.
    #[schema(value_type = String)]
    pub total_return_pct: Decimal,
    /// Fee earnings percentage.
    #[schema(value_type = String)]
    pub fee_earnings_pct: Decimal,
    /// IL percentage.
    #[schema(value_type = String)]
    pub il_pct: Decimal,
    /// Sharpe ratio.
    #[schema(value_type = String)]
    pub sharpe_ratio: Decimal,
    /// Max drawdown percentage.
    #[schema(value_type = String)]
    pub max_drawdown_pct: Decimal,
    /// Number of rebalances.
    pub rebalance_count: u32,
}

// ============================================================================
// Health Models
// ============================================================================

/// Health check response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Service status.
    pub status: ServiceStatus,
    /// Version.
    pub version: String,
    /// Uptime in seconds.
    pub uptime_secs: u64,
    /// Component health.
    pub components: ComponentHealth,
}

/// Service status.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    /// Service is healthy.
    Healthy,
    /// Service is degraded.
    Degraded,
    /// Service is unhealthy.
    Unhealthy,
}

/// Component health status.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComponentHealth {
    /// RPC connection status.
    pub rpc: bool,
    /// Database status.
    pub database: bool,
    /// Circuit breaker status.
    pub circuit_breaker: CircuitBreakerStatus,
}

/// Circuit breaker status.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CircuitBreakerStatus {
    /// Circuit is closed (normal).
    Closed,
    /// Circuit is open (blocking).
    Open,
    /// Circuit is half-open (testing).
    HalfOpen,
}

/// Metrics response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MetricsResponse {
    /// Request count.
    pub request_count: u64,
    /// Error count.
    pub error_count: u64,
    /// Average response time in milliseconds.
    pub avg_response_time_ms: f64,
    /// Active WebSocket connections.
    pub active_ws_connections: u32,
    /// Positions monitored.
    pub positions_monitored: u32,
    /// Strategies running.
    pub strategies_running: u32,
}

// ============================================================================
// Common Models
// ============================================================================

/// Success response wrapper.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SuccessResponse<T> {
    /// Success flag.
    pub success: bool,
    /// Response data.
    pub data: T,
}

impl<T> SuccessResponse<T> {
    /// Creates a new success response.
    pub fn new(data: T) -> Self {
        Self {
            success: true,
            data,
        }
    }
}

/// Message response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MessageResponse {
    /// Message.
    pub message: String,
}

impl MessageResponse {
    /// Creates a new message response.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}
