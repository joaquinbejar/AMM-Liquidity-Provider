//! Strategy handlers.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{
    CreateStrategyRequest, DecisionResponse, ListDecisionsResponse, ListStrategiesResponse,
    MessageResponse, RealizedPnLResponse, StrategyPerformanceResponse, StrategyResponse,
    StrategyResultsResponse,
};
use crate::state::AppState;
use crate::store::{Strategy, pnl_scope};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::Utc;
use clmm_lp_execution::prelude::{PoolPnL, PoolPositions};
use rust_decimal::Decimal;
use serde::Deserialize;
use solana_sdk::pubkey::Pubkey;
use tracing::info;
use utoipa::IntoParams;
use uuid::Uuid;

fn not_found() -> ApiError {
    ApiError::not_found("Strategy not found")
}

/// Finds a strategy. An identifier that is not a UUID cannot exist.
async fn find(state: &AppState, id: &str) -> ApiResult<Strategy> {
    let id = parse_id(id)?;
    state.strategies.get(id).await?.ok_or_else(not_found)
}

fn parse_id(id: &str) -> ApiResult<Uuid> {
    id.parse().map_err(|_| not_found())
}

/// List all strategies.
#[utoipa::path(
    get,
    path = "/strategies",
    tag = "Strategies",
    responses(
        (status = 200, description = "List of strategies", body = ListStrategiesResponse),
        (status = 503, description = "Database not available", body = ErrorResponse)
    )
)]
pub async fn list_strategies(
    State(state): State<AppState>,
) -> ApiResult<Json<ListStrategiesResponse>> {
    let strategies: Vec<StrategyResponse> = state
        .strategies
        .list()
        .await?
        .into_iter()
        .map(StrategyResponse::from)
        .collect();

    Ok(Json(ListStrategiesResponse {
        total: strategies.len(),
        strategies,
    }))
}

/// Get a specific strategy.
#[utoipa::path(
    get,
    path = "/strategies/{id}",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    responses(
        (status = 200, description = "Strategy details", body = StrategyResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse)
    )
)]
pub async fn get_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<StrategyResponse>> {
    Ok(Json(find(&state, &id).await?.into()))
}

/// Create a new strategy. It starts stopped.
#[utoipa::path(
    post,
    path = "/strategies",
    tag = "Strategies",
    request_body = CreateStrategyRequest,
    responses(
        (status = 201, description = "Strategy created", body = StrategyResponse),
        (status = 422, description = "Invalid request", body = ErrorResponse)
    )
)]
pub async fn create_strategy(
    State(state): State<AppState>,
    Json(request): Json<CreateStrategyRequest>,
) -> ApiResult<(StatusCode, Json<StrategyResponse>)> {
    request.validate()?;
    let strategy = Strategy::new(request);
    state.strategies.insert(&strategy).await?;
    info!(id = %strategy.id, name = %strategy.settings.name, "Strategy created");

    Ok((StatusCode::CREATED, Json(strategy.into())))
}

/// Update a strategy. If it is running, it restarts with the new settings.
#[utoipa::path(
    put,
    path = "/strategies/{id}",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    request_body = CreateStrategyRequest,
    responses(
        (status = 200, description = "Strategy updated", body = StrategyResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse),
        (status = 409, description = "Pool managed by another strategy", body = ErrorResponse),
        (status = 422, description = "Invalid request", body = ErrorResponse)
    )
)]
pub async fn update_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<CreateStrategyRequest>,
) -> ApiResult<Json<StrategyResponse>> {
    request.validate()?;
    let strategy = state
        .strategies
        .update(parse_id(&id)?, request)
        .await?
        .ok_or_else(not_found)?;
    state.supervisor.wake();
    info!(id = %id, "Strategy updated");

    Ok(Json(strategy.into()))
}

/// Delete a strategy, stopping it first.
#[utoipa::path(
    delete,
    path = "/strategies/{id}",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    responses(
        (status = 200, description = "Strategy deleted", body = MessageResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse)
    )
)]
pub async fn delete_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<MessageResponse>> {
    if !state.strategies.delete(parse_id(&id)?).await? {
        return Err(not_found());
    }
    state.supervisor.wake();
    info!(id = %id, "Strategy deleted");

    Ok(Json(MessageResponse::new("Strategy deleted")))
}

/// Start a strategy.
#[utoipa::path(
    post,
    path = "/strategies/{id}/start",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    responses(
        (status = 200, description = "Strategy started", body = MessageResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse),
        (status = 409, description = "Already running, or pool managed by another strategy",
            body = ErrorResponse)
    )
)]
pub async fn start_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<MessageResponse>> {
    let strategy = set_running(&state, &id, true).await?;
    let config = strategy
        .settings
        .executor_config(state.dry_run, &state.config.execution);

    Ok(Json(MessageResponse::new(format!(
        "Strategy started (dry_run={}, auto_execute={})",
        config.dry_run, config.auto_execute
    ))))
}

/// Stop a strategy.
#[utoipa::path(
    post,
    path = "/strategies/{id}/stop",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    responses(
        (status = 200, description = "Strategy stopped", body = MessageResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse),
        (status = 409, description = "Not running", body = ErrorResponse)
    )
)]
pub async fn stop_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<MessageResponse>> {
    set_running(&state, &id, false).await?;

    Ok(Json(MessageResponse::new("Strategy stopped")))
}

async fn set_running(state: &AppState, id: &str, running: bool) -> ApiResult<Strategy> {
    let strategy = find(state, id).await?;
    if !state.strategies.set_running(strategy.id, running).await? {
        let status = if running { "already" } else { "not" };
        return Err(ApiError::Conflict(format!("Strategy is {status} running")));
    }
    state.supervisor.wake();
    info!(id = %id, running, "Strategy changed");
    Ok(strategy)
}

/// Positions of the pool of a strategy, and the wallet whose positions it manages. A dry
/// run includes the ones of other wallets.
async fn managed(
    state: &AppState,
    strategy: &Strategy,
) -> ApiResult<(Pubkey, PoolPositions, Option<Pubkey>)> {
    let pool = strategy.settings.pool_address.parse();
    let pool = pool.map_err(|_| ApiError::internal("The strategy has an invalid pool"))?;
    let positions = state.monitor.pool_positions(&pool).await;
    let positions = positions.map_err(ApiError::from_store)?;
    let dry_run = state.dry_run || strategy.settings.dry_run;
    Ok((
        pool,
        positions,
        state.operator.wallet().filter(|_| !dry_run),
    ))
}

/// Get the performance of the positions of a strategy, open and closed.
#[utoipa::path(
    get,
    path = "/strategies/{id}/performance",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID")
    ),
    responses(
        (status = 200, description = "Strategy performance", body = StrategyPerformanceResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse)
    )
)]
pub async fn get_strategy_performance(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<StrategyPerformanceResponse>> {
    let strategy = find(&state, &id).await?;
    let (pool, positions, owner) = managed(&state, &strategy).await?;
    let totals = state.operator.store().totals(&pool).await;
    let totals = totals.map_err(ApiError::from_store)?;
    let pnl = PoolPnL::new(&positions, &totals, owner, Utc::now());
    let start = strategy
        .pnl_start
        .filter(|_| strategy.pnl_scope == Some(pnl_scope(owner)));
    let open_pnl_pct = pnl.open_usd.checked_div(pnl.entry_value_usd);

    Ok(Json(StrategyPerformanceResponse {
        strategy_id: id,
        positions: pnl.positions,
        unvalued_positions: pnl.unvalued,
        total_value_usd: pnl.value_usd,
        total_pnl_usd: pnl.net_usd(),
        open_pnl_usd: pnl.open_usd,
        open_pnl_pct: open_pnl_pct.unwrap_or_default() * Decimal::ONE_HUNDRED,
        realized_pnl_usd: pnl.realized_usd,
        total_costs_usd: pnl.cost_usd,
        total_fees_usd: pnl.fees_usd,
        total_rewards_usd: pnl.rewards_usd,
        pnl_since_start_usd: start.map(|start| pnl.net_usd() - start),
        total_il_pct: pnl.il_pct * Decimal::ONE_HUNDRED,
        rebalance_count: totals.rebalances,
        total_tx_costs_lamports: totals.fee_lamports,
    }))
}

/// Parameters of the lists of a strategy.
#[derive(Debug, Deserialize, IntoParams)]
pub struct HistoryQuery {
    /// Maximum number of elements, up to 500. Default: 50.
    pub limit: Option<u32>,
}

impl HistoryQuery {
    fn limit(&self) -> u32 {
        self.limit.unwrap_or(50).min(500)
    }
}

/// List what the positions of a strategy made until they were closed or changed.
#[utoipa::path(
    get,
    path = "/strategies/{id}/results",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID"),
        HistoryQuery
    ),
    responses(
        (status = 200, description = "Last results, newest first", body = StrategyResultsResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse)
    )
)]
pub async fn list_strategy_results(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<StrategyResultsResponse>> {
    let strategy = find(&state, &id).await?;
    let (_, positions, owner) = managed(&state, &strategy).await?;
    let mut results = positions.realized;
    results.retain(|r| owner.is_none() || r.owner == owner);

    Ok(Json(StrategyResultsResponse {
        total: results.len(),
        results: results
            .iter()
            .take(query.limit() as usize)
            .map(RealizedPnLResponse::from)
            .collect(),
    }))
}

/// List what a strategy decided, and why. The same decision in a row is only listed
/// once.
#[utoipa::path(
    get,
    path = "/strategies/{id}/decisions",
    tag = "Strategies",
    params(
        ("id" = String, Path, description = "Strategy ID"),
        HistoryQuery
    ),
    responses(
        (status = 200, description = "Last decisions, newest first", body = ListDecisionsResponse),
        (status = 404, description = "Strategy not found", body = ErrorResponse)
    )
)]
pub async fn list_strategy_decisions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<ListDecisionsResponse>> {
    let strategy = find(&state, &id).await?;
    let decisions = state.decisions.recent(strategy.id, query.limit()).await;
    let decisions = decisions.map_err(ApiError::from_store)?;
    Ok(Json(ListDecisionsResponse {
        decisions: decisions.iter().map(DecisionResponse::from).collect(),
    }))
}
