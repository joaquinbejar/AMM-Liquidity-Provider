//! API request and response models.

use clmm_lp_execution::prelude::{
    DecisionRecord, MonitoredPosition, Operation, OperationStatus, PositionPnL, RealizedPnL,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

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
    /// Maximum amount of token A to deposit, in its smallest unit.
    pub amount_a: u64,
    /// Maximum amount of token B to deposit, in its smallest unit.
    pub amount_b: u64,
    /// Slippage tolerance in basis points.
    #[serde(default = "default_slippage")]
    pub slippage_tolerance_bps: u16,
    /// Identifier for the operation, chosen by the client. Repeating a request with
    /// the same one does not repeat the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub operation_id: Option<Uuid>,
}

/// Slippage of the operations without one, in basis points.
pub(crate) const DEFAULT_SLIPPAGE_BPS: u16 = 50;

fn default_slippage() -> u16 {
    DEFAULT_SLIPPAGE_BPS
}

/// Request to add liquidity to a position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct IncreaseRequest {
    /// Maximum amount of token A to deposit, in its smallest unit.
    pub amount_a: u64,
    /// Maximum amount of token B to deposit, in its smallest unit.
    pub amount_b: u64,
    /// Slippage tolerance in basis points.
    #[serde(default = "default_slippage")]
    pub slippage_tolerance_bps: u16,
    /// Identifier for the operation, chosen by the client. Repeating a request with
    /// the same one does not repeat the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub operation_id: Option<Uuid>,
}

/// Request to remove part of the liquidity of a position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecreaseRequest {
    /// Percentage of the liquidity (50 is half of it).
    #[schema(value_type = String)]
    pub liquidity_pct: Decimal,
    /// Slippage tolerance in basis points.
    #[serde(default = "default_slippage")]
    pub slippage_tolerance_bps: u16,
}

/// [`DecreaseRequest`] that can be repeated.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RepeatableDecreaseRequest {
    /// What to remove.
    #[serde(flatten)]
    pub decrease: DecreaseRequest,
    /// Identifier for the operation, chosen by the client. Repeating a request with
    /// the same one does not repeat the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub operation_id: Option<Uuid>,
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

/// Answer to a request that changes a position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ActionResponse {
    /// What happened.
    pub message: String,
    /// Operation that was started. Missing in dry run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationResponse>,
}

/// Something that could not be closed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloseFailure {
    /// Position address, if it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_address: Option<String>,
    /// Reason.
    pub error: String,
}

/// Answer to the request to close every position.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloseAllResponse {
    /// What happened.
    pub message: String,
    /// Operations that were started. Empty in dry run.
    pub operations: Vec<OperationResponse>,
    /// Positions that could not be closed. The request can be repeated.
    pub failed: Vec<CloseFailure>,
}

/// A change of a position. It can need several transactions.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OperationResponse {
    /// Identifier.
    pub id: String,
    /// Kind: open, increase, decrease, collect, close or rebalance.
    pub kind: String,
    /// Status: running, done or failed.
    pub status: String,
    /// Next transaction, if it is running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Who asked for it, and why.
    pub reason: String,
    /// Pool address.
    pub pool_address: String,
    /// Position that is changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_address: Option<String>,
    /// Position that is opened. It exists once the operation is done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_position_address: Option<String>,
    /// Token A that went to the wallet, or left it if negative, in its smallest unit.
    pub amount_a: String,
    /// Token B that went to the wallet, or left it if negative, in its smallest unit.
    pub amount_b: String,
    /// Fees of the transactions, in lamports.
    pub fee_lamports: u64,
    /// Fees and value lost in the swap, in USD.
    #[schema(value_type = String)]
    pub cost_usd: Decimal,
    /// Whether it can be retried: a rebalance failed with its tokens in the wallet.
    pub can_retry: bool,
    /// Maximum slippage of each transaction, in basis points.
    pub slippage_tolerance_bps: u16,
    /// Signatures of the confirmed transactions.
    pub signatures: Vec<String>,
    /// Failed attempts of the current step.
    pub attempts: u32,
    /// Time of the next attempt.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub retry_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Last error. If it failed, it says where the tokens are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Creation time.
    #[schema(value_type = String)]
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Time of the last change.
    #[schema(value_type = String)]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl From<&Operation> for OperationResponse {
    fn from(operation: &Operation) -> Self {
        let running = operation.status == OperationStatus::Running;
        Self {
            id: operation.id.to_string(),
            kind: operation.request.kind().to_string(),
            status: operation.status.as_str().to_string(),
            step: running.then(|| format!("{:?}", operation.step).to_lowercase()),
            reason: operation.reason.clone(),
            pool_address: operation.pool.to_string(),
            position_address: operation.request.position().map(|p| p.to_string()),
            new_position_address: operation.new_position.map(|p| p.to_string()),
            amount_a: operation.amount_a.to_string(),
            amount_b: operation.amount_b.to_string(),
            fee_lamports: operation.fee_lamports,
            cost_usd: operation.cost_usd,
            can_retry: operation.can_retry(),
            slippage_tolerance_bps: operation.slippage_bps,
            signatures: operation.signatures.clone(),
            attempts: operation.attempts,
            retry_at: operation.retry_at,
            error: operation.error.clone(),
            created_at: operation.created_at,
            updated_at: operation.updated_at,
        }
    }
}

/// List operations response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListOperationsResponse {
    /// Last operations, newest first.
    pub operations: Vec<OperationResponse>,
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
    /// Unrealized PnL in USD, without fees nor rewards.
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
    /// Uncollected rewards of the pool in USD.
    #[schema(value_type = String)]
    pub pending_rewards_usd: Decimal,
    /// Rewards of the pool earned in USD.
    #[schema(value_type = String)]
    pub rewards_earned_usd: Decimal,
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
            pending_rewards_usd: pnl.pending_rewards_usd,
            rewards_earned_usd: pnl.rewards_usd,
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

/// Request to create or replace a strategy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateStrategyRequest {
    /// Strategy name.
    pub name: String,
    /// What it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Pool whose positions it manages.
    pub pool_address: String,
    /// Strategy type.
    pub strategy_type: StrategyType,
    /// Strategy parameters.
    #[serde(default)]
    pub parameters: StrategyParameters,
    /// Whether to execute the decisions. Without it, they are only logged.
    #[serde(default)]
    pub auto_execute: bool,
    /// Whether to only simulate the actions. The dry run of the server wins.
    #[serde(default = "default_dry_run")]
    pub dry_run: bool,
}

fn default_dry_run() -> bool {
    true
}

/// Strategy type. They are the same ones of the simulations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrategyType {
    /// Never rebalances.
    #[default]
    StaticRange,
    /// Rebalances every `min_rebalance_interval_hours`.
    Periodic,
    /// Rebalances out of range, or `rebalance_threshold_pct` away from its center.
    Threshold,
    /// Rebalances out of range, or with an impermanent loss of
    /// `rebalance_threshold_pct`.
    IlLimit,
}

impl StrategyType {
    /// Name used in the API and in the database.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StaticRange => "static_range",
            Self::Periodic => "periodic",
            Self::Threshold => "threshold",
            Self::IlLimit => "il_limit",
        }
    }
}

/// Strategy parameters. Percentages are like 5 for a 5%.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StrategyParameters {
    /// Total width of the new ranges (10 is ±5%). Default: 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub range_width_pct: Option<Decimal>,
    /// What causes a rebalance, for the threshold and IL limit types. Default: 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub rebalance_threshold_pct: Option<Decimal>,
    /// Impermanent loss that closes a position. It counts since the position was opened
    /// or changed, so a rebalance starts again. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub max_il_pct: Option<Decimal>,
    /// Loss in USD that closes every position and stops the strategy. It counts since the
    /// strategy was started, with the positions already closed and the costs. Default:
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub max_loss_usd: Option<Decimal>,
    /// Uncollected fees and rewards in USD that are collected. Default: 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub min_fees_to_collect_usd: Option<Decimal>,
    /// Evaluation interval in seconds. Default: 300.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_interval_secs: Option<u64>,
    /// Minimum hours between rebalances. Default: 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_rebalance_interval_hours: Option<u64>,
}

/// Strategy response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyResponse {
    /// Strategy ID.
    pub id: String,
    /// Strategy name.
    pub name: String,
    /// What it is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Pool address.
    pub pool_address: String,
    /// Strategy type.
    pub strategy_type: StrategyType,
    /// Strategy parameters.
    pub parameters: StrategyParameters,
    /// Whether strategy is running.
    pub running: bool,
    /// Whether it executes its decisions.
    pub auto_execute: bool,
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

/// Performance of the positions that a strategy manages, since tracking began. The ones
/// already closed count too.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyPerformanceResponse {
    /// Strategy ID.
    pub strategy_id: String,
    /// Open positions in its pool.
    pub positions: u32,
    /// Open positions without prices, not included in the totals.
    pub unvalued_positions: u32,
    /// Current value in USD.
    #[schema(value_type = String)]
    pub total_value_usd: Decimal,
    /// Total PnL in USD: the open and the realized ones, minus the costs.
    #[schema(value_type = String)]
    pub total_pnl_usd: Decimal,
    /// PnL of the open positions in USD.
    #[schema(value_type = String)]
    pub open_pnl_usd: Decimal,
    /// PnL of the open positions, as a percentage of their value at the start.
    #[schema(value_type = String)]
    pub open_pnl_pct: Decimal,
    /// PnL in USD of the positions that were closed, or changed.
    #[schema(value_type = String)]
    pub realized_pnl_usd: Decimal,
    /// Transactions and value lost in the swaps in USD.
    #[schema(value_type = String)]
    pub total_costs_usd: Decimal,
    /// Total fees earned in USD. They are part of the PnL.
    #[schema(value_type = String)]
    pub total_fees_usd: Decimal,
    /// Total rewards earned in USD. They are part of the PnL.
    #[schema(value_type = String)]
    pub total_rewards_usd: Decimal,
    /// Total PnL in USD since the strategy was started. It is what counts for its
    /// maximum loss. Missing until its first evaluation.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub pnl_since_start_usd: Option<Decimal>,
    /// Mean IL percentage of the open positions (-5 is a 5% loss).
    #[schema(value_type = String)]
    pub total_il_pct: Decimal,
    /// Rebalances done in its pool.
    pub rebalance_count: u32,
    /// Fees of the transactions in its pool, in lamports.
    pub total_tx_costs_lamports: u64,
}

/// What a position made until it was closed, or its liquidity changed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RealizedPnLResponse {
    /// Position address.
    pub position_address: String,
    /// Start.
    #[schema(value_type = String)]
    pub since: chrono::DateTime<chrono::Utc>,
    /// End.
    #[schema(value_type = String)]
    pub until: chrono::DateTime<chrono::Utc>,
    /// Value in USD at the start.
    #[schema(value_type = String)]
    pub entry_value_usd: Decimal,
    /// Value in USD at the end, without fees.
    #[schema(value_type = String)]
    pub exit_value_usd: Decimal,
    /// Value in USD, at the end, of holding the tokens instead.
    #[schema(value_type = String)]
    pub hodl_value_usd: Decimal,
    /// Fees in USD.
    #[schema(value_type = String)]
    pub fees_usd: Decimal,
    /// Rewards in USD.
    #[schema(value_type = String)]
    pub rewards_usd: Decimal,
    /// Net PnL in USD. The costs of the operations are not included.
    #[schema(value_type = String)]
    pub net_pnl_usd: Decimal,
}

impl From<&RealizedPnL> for RealizedPnLResponse {
    fn from(result: &RealizedPnL) -> Self {
        Self {
            position_address: result.position.to_string(),
            since: result.since,
            until: result.until,
            entry_value_usd: result.entry_value_usd,
            exit_value_usd: result.exit_value_usd,
            hodl_value_usd: result.hodl_value_usd,
            fees_usd: result.fees_usd,
            rewards_usd: result.rewards_usd,
            net_pnl_usd: result.net_usd(),
        }
    }
}

/// Results of the positions of a strategy that are over.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StrategyResultsResponse {
    /// Last results, newest first.
    pub results: Vec<RealizedPnLResponse>,
    /// Total count.
    pub total: usize,
}

/// What a strategy decided about a position, and why.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecisionResponse {
    /// Identifier.
    pub id: String,
    /// Position address.
    pub position_address: String,
    /// Action: hold, rebalance, close or collect.
    pub action: String,
    /// Why, with the values of the last time.
    pub reason: String,
    /// What happened: held, delayed, logged, simulated, done, started, failed or ignored.
    pub outcome: String,
    /// More about what happened: an error, or the cost of a rebalance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Operation that it started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// Position that replaced it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_position_address: Option<String>,
    /// First time.
    #[schema(value_type = String)]
    pub first_at: chrono::DateTime<chrono::Utc>,
    /// Last time.
    #[schema(value_type = String)]
    pub last_at: chrono::DateTime<chrono::Utc>,
    /// Times in a row.
    pub times: u32,
}

impl From<&DecisionRecord> for DecisionResponse {
    fn from(decision: &DecisionRecord) -> Self {
        Self {
            id: decision.id.to_string(),
            position_address: decision.position.to_string(),
            action: decision.action.clone(),
            reason: decision.reason.clone(),
            outcome: decision.outcome.as_str().to_string(),
            detail: decision.detail.clone(),
            operation_id: decision.operation.map(|id| id.to_string()),
            new_position_address: decision.new_position.map(|p| p.to_string()),
            first_at: decision.first_at,
            last_at: decision.last_at,
            times: decision.times,
        }
    }
}

/// Decisions of a strategy.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListDecisionsResponse {
    /// Last decisions, newest first.
    pub decisions: Vec<DecisionResponse>,
}

// ============================================================================
// Pool Models
// ============================================================================

/// Token of a pool.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TokenResponse {
    /// Mint address.
    pub mint: String,
    /// Symbol, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Decimals.
    pub decimals: u8,
}

/// Pool response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PoolResponse {
    /// Pool address.
    pub address: String,
    /// Protocol name.
    pub protocol: String,
    /// Token A.
    pub token_a: TokenResponse,
    /// Token B.
    pub token_b: TokenResponse,
    /// Current tick.
    pub current_tick: i32,
    /// Tick spacing.
    pub tick_spacing: i32,
    /// Current price of token A in token B.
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
    /// Fees of the last day in a year over the TVL, as a percentage. It is the
    /// mean of the pool, not what a position would earn.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub fee_apr_pct: Option<Decimal>,
}

/// Price and volume of an hour.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PoolHour {
    /// Start of the hour.
    #[schema(value_type = String)]
    pub time: chrono::DateTime<chrono::Utc>,
    /// Last price of token A in token B.
    #[schema(value_type = String)]
    pub price: Decimal,
    /// Volume in token B.
    #[schema(value_type = String)]
    pub volume: Decimal,
}

/// Hourly history of a pool.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PoolHistoryResponse {
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// Hours, oldest first.
    pub hours: Vec<PoolHour>,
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
    /// Total rewards earned in USD.
    #[schema(value_type = String)]
    pub total_rewards_usd: Decimal,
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
    /// Initial capital, in token B.
    #[schema(value_type = String)]
    pub initial_capital: Decimal,
    /// First day.
    #[schema(value_type = String, format = Date)]
    pub start_date: chrono::NaiveDate,
    /// Last day, included.
    #[schema(value_type = String, format = Date)]
    pub end_date: chrono::NaiveDate,
    /// Strategy type.
    #[serde(default)]
    pub strategy_type: StrategyType,
    /// Strategy parameters. The strategy is evaluated every hour.
    #[serde(default)]
    pub parameters: StrategyParameters,
    /// Transaction cost of each rebalance, in token B. Default: 0.
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub transaction_cost: Decimal,
    /// Slippage of the rebalance swaps, as a percentage. Default: 0.1.
    #[serde(default = "default_swap_slippage")]
    #[schema(value_type = Option<String>)]
    pub slippage_pct: Decimal,
}

fn default_swap_slippage() -> Decimal {
    Decimal::new(1, 1)
}

/// Simulation response. Amounts are in token B, and losses are negative.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationResponse {
    /// Pool address.
    pub pool_address: String,
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// First hour with data. It can be later than the requested one.
    #[schema(value_type = String)]
    pub start: chrono::DateTime<chrono::Utc>,
    /// Last hour with data.
    #[schema(value_type = String)]
    pub end: chrono::DateTime<chrono::Utc>,
    /// Price at the start.
    #[schema(value_type = String)]
    pub entry_price: Decimal,
    /// Price at the end.
    #[schema(value_type = String)]
    pub final_price: Decimal,
    /// Initial capital.
    #[schema(value_type = String)]
    pub initial_capital: Decimal,
    /// Final value, with fees.
    #[schema(value_type = String)]
    pub final_value: Decimal,
    /// Total return percentage.
    #[schema(value_type = String)]
    pub total_return_pct: Decimal,
    /// Fees earned.
    #[schema(value_type = String)]
    pub fees_earned: Decimal,
    /// Impermanent loss.
    #[schema(value_type = String)]
    pub impermanent_loss: Decimal,
    /// Final value of holding the initial tokens instead.
    #[schema(value_type = String)]
    pub hodl_value: Decimal,
    /// Sharpe ratio, if there is enough data.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub sharpe_ratio: Option<Decimal>,
    /// Max drawdown percentage.
    #[schema(value_type = String)]
    pub max_drawdown_pct: Decimal,
    /// Percentage of the time in range.
    #[schema(value_type = String)]
    pub time_in_range_pct: Decimal,
    /// Number of rebalances.
    pub rebalance_count: u32,
    /// Cost of the rebalances.
    #[schema(value_type = String)]
    pub rebalance_cost: Decimal,
    /// Whether the strategy closed the position before the end.
    pub closed_early: bool,
    /// What the simulation takes for granted.
    pub assumptions: Vec<String>,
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
    /// Database status. Missing if there is no database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<bool>,
    /// Whether this replica executes strategies.
    pub leader: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decrease_can_have_an_identifier() {
        let read = |json| serde_json::from_str::<RepeatableDecreaseRequest>(json).unwrap();

        let old = read(r#"{"liquidity_pct": "12.5"}"#);
        assert_eq!(old.decrease.liquidity_pct, Decimal::new(125, 1));
        assert_eq!(old.decrease.slippage_tolerance_bps, DEFAULT_SLIPPAGE_BPS);
        assert_eq!(old.operation_id, None);

        let id = Uuid::new_v4();
        let new = read(&format!(
            r#"{{"liquidity_pct": 50, "slippage_tolerance_bps": 10, "operation_id": "{id}"}}"#
        ));
        assert_eq!(new.decrease.liquidity_pct, Decimal::from(50));
        assert_eq!(new.decrease.slippage_tolerance_bps, 10);
        assert_eq!(new.operation_id, Some(id));
    }
}
