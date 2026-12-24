//! Strategy handlers.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{
    CreateStrategyRequest, ListStrategiesResponse, MessageResponse, StrategyPerformanceResponse,
    StrategyResponse,
};
use crate::state::AppState;
use crate::store::Strategy;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rust_decimal::Decimal;
use tracing::info;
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
    let config = strategy.settings.executor_config(state.dry_run);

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

/// Get the performance of the positions of a strategy.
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
    let pool = find(&state, &id).await?.settings.pool_address;
    let mut positions = state.monitor.get_positions().await;
    positions.retain(|p| p.pool.to_string() == pool);
    let total = positions.len();

    let (mut rebalance_count, mut total_tx_costs_lamports) = (0, 0);
    for position in &positions {
        if let Some(summary) = state.lifecycle.get_summary(&position.address).await {
            rebalance_count += summary.rebalance_count;
            total_tx_costs_lamports += summary.total_tx_costs_lamports;
        }
    }

    positions.retain(|p| p.pnl.valued_at.is_some());
    let sum = |value: fn(&clmm_lp_execution::prelude::PositionPnL) -> Decimal| {
        positions.iter().map(|p| value(&p.pnl)).sum::<Decimal>()
    };
    let percent = |value: Decimal, total: Decimal| {
        value.checked_div(total).unwrap_or_default() * Decimal::ONE_HUNDRED
    };
    let total_pnl_usd = sum(|pnl| pnl.net_pnl_usd);

    Ok(Json(StrategyPerformanceResponse {
        strategy_id: id,
        positions: total as u32,
        unvalued_positions: (total - positions.len()) as u32,
        total_value_usd: sum(|pnl| pnl.current_value_usd),
        total_pnl_usd,
        total_pnl_pct: percent(total_pnl_usd, sum(|pnl| pnl.entry_value_usd)),
        total_fees_usd: sum(|pnl| pnl.fees_usd),
        total_il_pct: percent(sum(|pnl| pnl.il_pct), Decimal::from(positions.len())),
        rebalance_count,
        total_tx_costs_lamports,
    }))
}
