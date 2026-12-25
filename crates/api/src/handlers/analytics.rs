//! Analytics handlers.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{PortfolioAnalyticsResponse, SimulationRequest, SimulationResponse};
use crate::state::AppState;
use axum::{Json, extract::State};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use clmm_lp_data::prelude::{Costs, HOUR, PoolCandle, PoolMarket};
use clmm_lp_protocols::prelude::WhirlpoolReader;
use clmm_lp_simulation::prelude::simulate;
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use tracing::warn;

/// Get portfolio analytics.
#[utoipa::path(
    get,
    path = "/analytics/portfolio",
    tag = "Analytics",
    responses(
        (status = 200, description = "Portfolio analytics", body = PortfolioAnalyticsResponse)
    )
)]
pub async fn get_portfolio_analytics(
    State(state): State<AppState>,
) -> ApiResult<Json<PortfolioAnalyticsResponse>> {
    let positions = state.monitor.get_positions().await;

    let mut total_value = Decimal::ZERO;
    let mut total_pnl = Decimal::ZERO;
    let mut total_fees = Decimal::ZERO;
    let mut total_rewards = Decimal::ZERO;
    let mut total_il = Decimal::ZERO;
    let mut total_entry = Decimal::ZERO;
    let mut in_range_count = 0u32;
    let mut valued_count = 0u32;
    let mut best_pnl = Decimal::MIN;
    let mut worst_pnl = Decimal::MAX;
    let mut best_position = None;
    let mut worst_position = None;

    for position in &positions {
        if position.in_range {
            in_range_count += 1;
        }
        if position.pnl.valued_at.is_none() {
            continue;
        }

        valued_count += 1;
        total_entry += position.pnl.entry_value_usd;
        total_value += position.pnl.current_value_usd;
        total_pnl += position.pnl.net_pnl_usd;
        total_fees += position.pnl.fees_usd;
        total_rewards += position.pnl.rewards_usd;
        total_il += position.pnl.il_pct * Decimal::ONE_HUNDRED;

        if position.pnl.net_pnl_pct > best_pnl {
            best_pnl = position.pnl.net_pnl_pct;
            best_position = Some(position.address.to_string());
        }

        if position.pnl.net_pnl_pct < worst_pnl {
            worst_pnl = position.pnl.net_pnl_pct;
            worst_position = Some(position.address.to_string());
        }
    }

    let position_count = positions.len() as u32;
    let avg_il = if valued_count > 0 {
        total_il / Decimal::from(valued_count)
    } else {
        Decimal::ZERO
    };

    let total_pnl_pct = if total_entry > Decimal::ZERO {
        (total_pnl / total_entry) * Decimal::from(100)
    } else {
        Decimal::ZERO
    };

    let response = PortfolioAnalyticsResponse {
        total_value_usd: total_value,
        total_pnl_usd: total_pnl,
        total_pnl_pct,
        total_fees_usd: total_fees,
        total_rewards_usd: total_rewards,
        total_il_pct: avg_il,
        active_positions: position_count,
        unvalued_positions: position_count - valued_count,
        positions_in_range: in_range_count,
        best_position,
        worst_position,
    };

    Ok(Json(response))
}

/// Longest simulation, in days.
const MAX_DAYS: i64 = 365;

/// Simulate a position with the real history of a pool.
#[utoipa::path(
    post,
    path = "/analytics/simulate",
    tag = "Analytics",
    request_body = SimulationRequest,
    responses(
        (status = 200, description = "Simulation results", body = SimulationResponse),
        (status = 404, description = "Pool not found", body = ErrorResponse),
        (status = 422, description = "Invalid request", body = ErrorResponse),
        (status = 503, description = "Market data not available", body = ErrorResponse)
    )
)]
pub async fn run_simulation(
    State(state): State<AppState>,
    Json(request): Json<SimulationRequest>,
) -> ApiResult<Json<SimulationResponse>> {
    validate(&request)?;
    let timestamp = |date: NaiveDate| {
        let seconds = date.and_time(NaiveTime::MIN).and_utc().timestamp();
        u64::try_from(seconds).unwrap_or_default()
    };
    let start = timestamp(request.start_date);
    let end = timestamp(request.end_date) + 24 * HOUR - 1;

    let mut market = PoolMarket::load(
        &WhirlpoolReader::new(state.provider.clone()),
        &state.history,
        &request.pool_address,
        start,
        end.min(u64::try_from(Utc::now().timestamp()).unwrap_or_default()),
    )
    .await
    .map_err(ApiError::from_chain)?;

    if let Some(database) = &state.database
        && let Err(e) = market.load_liquidity(database).await
    {
        // The answer says what it uses
        warn!(error = %format!("{e:#}"), "Simulating with the current liquidity");
    }
    let max_loss = match request.parameters.max_loss_usd {
        Some(max_loss) => Some((max_loss, usd_price(&state, &market.mint_b).await?)),
        None => None,
    };

    simulate_position(&request, &market, max_loss).map(Json)
}

async fn usd_price(state: &AppState, mint: &str) -> ApiResult<Decimal> {
    let unavailable =
        || ApiError::ServiceUnavailable("The price of token B in USD is not available".to_string());
    let mint: Pubkey = mint.parse().map_err(|_| unavailable())?;
    let prices = state.operator.prices().usd_prices(&[mint]).await;
    prices
        .ok()
        .and_then(|prices| prices.get(&mint).copied())
        .filter(|price| !price.is_zero())
        .ok_or_else(unavailable)
}

fn validate(request: &SimulationRequest) -> ApiResult<()> {
    let days = (request.end_date - request.start_date).num_days();
    let error = if request.pool_address.parse::<Pubkey>().is_err() {
        "pool_address is not valid"
    } else if request.tick_lower >= request.tick_upper {
        "tick_lower must be less than tick_upper"
    } else if days < 0 {
        "start_date must not be after end_date"
    } else if days >= MAX_DAYS {
        "the period must be of one year at most"
    } else if request.start_date > Utc::now().date_naive() {
        "start_date must not be in the future"
    } else if request.initial_capital <= Decimal::ZERO {
        "initial_capital must be positive"
    } else if request.transaction_cost < Decimal::ZERO {
        "transaction_cost must not be negative"
    } else if request.slippage_pct < Decimal::ZERO || request.slippage_pct > Decimal::ONE_HUNDRED {
        "slippage_pct must be between 0 and 100"
    } else {
        return request.parameters.validate(request.strategy_type);
    };
    Err(ApiError::Validation(error.to_string()))
}

fn simulate_position(
    request: &SimulationRequest,
    market: &PoolMarket,
    max_loss: Option<(Decimal, Decimal)>,
) -> ApiResult<SimulationResponse> {
    let invalid = |reason: &str| ApiError::Validation(reason.to_string());
    let costs = Costs {
        transaction: request.transaction_cost,
        slippage: request.slippage_pct / Decimal::ONE_HUNDRED,
    };
    let range = market
        .tick_range(request.tick_lower, request.tick_upper)
        .ok_or_else(|| invalid("the range is not valid for this pool"))?;
    let mut assumptions = market.assumptions(costs);
    let max_loss = max_loss.map(|(usd, price)| {
        let loss = usd / price;
        assumptions.push(format!(
            "The maximum loss of {usd} USD is {:.2} {}, at the current price.",
            loss, market.symbol_b
        ));
        loss
    });
    let summary = simulate(
        &market.config(request.initial_capital, range, costs),
        &market.prices(),
        &market.volume(),
        &market.hourly_liquidity(),
        &request
            .parameters
            .simulated(request.strategy_type, max_loss),
    )
    .map_err(|e| invalid(&e.to_string()))?
    .summary;

    let time = |candle: Option<&PoolCandle>| {
        candle
            .and_then(|c| i64::try_from(c.timestamp).ok())
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .unwrap_or_default()
    };
    Ok(SimulationResponse {
        pool_address: market.pool.clone(),
        symbol_a: market.symbol_a.clone(),
        symbol_b: market.symbol_b.clone(),
        start: time(market.candles.first()),
        end: time(market.candles.last()),
        entry_price: summary.entry_price.value,
        final_price: summary.final_price.value,
        initial_capital: summary.initial_capital,
        final_value: summary.final_value,
        total_return_pct: summary.per_capital(summary.net_pnl) * Decimal::ONE_HUNDRED,
        fees_earned: summary.total_fees,
        impermanent_loss: summary.total_il,
        hodl_value: summary.hodl_value,
        sharpe_ratio: summary.to_result().sharpe_ratio(Decimal::ZERO),
        max_drawdown_pct: summary.max_drawdown_pct * Decimal::ONE_HUNDRED,
        time_in_range_pct: summary.time_in_range_pct() * Decimal::ONE_HUNDRED,
        rebalance_count: summary.rebalance_count,
        rebalance_cost: summary.total_rebalance_cost,
        closed_early: summary.closed_early,
        assumptions,
    })
}
