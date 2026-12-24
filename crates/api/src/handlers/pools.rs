//! Pool handlers.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{
    ListPoolsResponse, PoolHistoryResponse, PoolHour, PoolResponse, PoolStateResponse,
    TokenResponse,
};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::{DateTime, Utc};
use clmm_lp_data::prelude::{HOUR, OrcaPool, OrcaToken};
use clmm_lp_protocols::prelude::{WhirlpoolReader, WhirlpoolState};
use rust_decimal::Decimal;
use serde::Deserialize;
use solana_sdk::pubkey::Pubkey;
use tracing::warn;
use utoipa::IntoParams;

const PROTOCOL: &str = "orca_whirlpool";

/// Query of the pool list.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListPoolsQuery {
    /// Number of pools, up to 100. Default: 50.
    #[param(minimum = 1, maximum = 100)]
    limit: Option<usize>,
}

impl From<OrcaToken> for TokenResponse {
    fn from(token: OrcaToken) -> Self {
        Self {
            mint: token.address,
            symbol: Some(token.symbol),
            decimals: token.decimals,
        }
    }
}

impl From<OrcaPool> for PoolResponse {
    fn from(pool: OrcaPool) -> Self {
        Self {
            fee_apr_pct: percent(pool.fee_apr()),
            address: pool.address,
            protocol: PROTOCOL.to_string(),
            token_a: pool.token_a.into(),
            token_b: pool.token_b.into(),
            current_tick: pool.tick_current_index,
            tick_spacing: i32::from(pool.tick_spacing),
            price: pool.price,
            liquidity: pool.liquidity,
            // Millionths to basis points
            fee_rate_bps: Decimal::from(pool.fee_rate) / Decimal::ONE_HUNDRED,
            volume_24h_usd: pool.stats.day.volume,
            tvl_usd: pool.tvl_usdc,
        }
    }
}

fn percent(fraction: Option<Decimal>) -> Option<Decimal> {
    fraction.map(|f| (f * Decimal::ONE_HUNDRED).round_dp(4))
}

/// List the pools with the most volume in the last day.
#[utoipa::path(
    get,
    path = "/pools",
    tag = "Pools",
    params(ListPoolsQuery),
    responses(
        (status = 200, description = "List of pools", body = ListPoolsResponse),
        (status = 503, description = "Pool data not available", body = ErrorResponse)
    )
)]
pub async fn list_pools(
    State(state): State<AppState>,
    Query(query): Query<ListPoolsQuery>,
) -> ApiResult<Json<ListPoolsResponse>> {
    let pools: Vec<PoolResponse> = state
        .pools
        .top()
        .await?
        .into_iter()
        .take(query.limit.unwrap_or(50))
        .map(PoolResponse::from)
        .collect();

    Ok(Json(ListPoolsResponse {
        total: pools.len(),
        pools,
    }))
}

/// Reads a pool from the chain, and its price.
async fn read_pool(
    state: &AppState,
    address: &str,
) -> ApiResult<(WhirlpoolState, (u8, u8), Decimal)> {
    if address.parse::<Pubkey>().is_err() {
        return Err(ApiError::bad_request("Invalid pool address"));
    }
    let reader = WhirlpoolReader::new(state.provider.clone());
    let pool = reader
        .get_pool_state(address)
        .await
        .map_err(ApiError::from_chain)?;
    let decimals = reader
        .get_decimals(&pool)
        .await
        .map_err(ApiError::from_chain)?;
    let price = pool.price_with_decimals(decimals.0, decimals.1);
    Ok((pool, decimals, price))
}

/// Get pool details.
#[utoipa::path(
    get,
    path = "/pools/{address}",
    tag = "Pools",
    params(
        ("address" = String, Path, description = "Pool address")
    ),
    responses(
        (status = 200, description = "Pool details", body = PoolResponse),
        (status = 404, description = "Pool not found", body = ErrorResponse),
        (status = 503, description = "RPC not available", body = ErrorResponse)
    )
)]
pub async fn get_pool(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ApiResult<Json<PoolResponse>> {
    let (chain, statistics) = tokio::join!(read_pool(&state, &address), state.pools.find(&address));
    let (pool, decimals, price) = chain?;
    // The chain is what matters: without the statistics there is still an answer
    let statistics = statistics.unwrap_or_else(|e| {
        warn!(pool = %address, error = %e, "No statistics of the pool");
        None
    });
    let (symbol_a, symbol_b) = statistics
        .as_ref()
        .map(|s| (s.token_a.symbol.clone(), s.token_b.symbol.clone()))
        .unzip();

    Ok(Json(PoolResponse {
        fee_rate_bps: pool.fee_rate_bps(),
        address: pool.address,
        protocol: PROTOCOL.to_string(),
        token_a: TokenResponse {
            mint: pool.token_mint_a.to_string(),
            symbol: symbol_a,
            decimals: decimals.0,
        },
        token_b: TokenResponse {
            mint: pool.token_mint_b.to_string(),
            symbol: symbol_b,
            decimals: decimals.1,
        },
        current_tick: pool.tick_current,
        tick_spacing: i32::from(pool.tick_spacing),
        price,
        liquidity: pool.liquidity.to_string(),
        volume_24h_usd: statistics.as_ref().and_then(|s| s.stats.day.volume),
        tvl_usd: statistics.as_ref().and_then(|s| s.tvl_usdc),
        fee_apr_pct: percent(statistics.as_ref().and_then(OrcaPool::fee_apr)),
    }))
}

/// Get current pool state.
#[utoipa::path(
    get,
    path = "/pools/{address}/state",
    tag = "Pools",
    params(
        ("address" = String, Path, description = "Pool address")
    ),
    responses(
        (status = 200, description = "Current pool state", body = PoolStateResponse),
        (status = 404, description = "Pool not found", body = ErrorResponse),
        (status = 503, description = "RPC not available", body = ErrorResponse)
    )
)]
pub async fn get_pool_state(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ApiResult<Json<PoolStateResponse>> {
    let (pool, _, price) = read_pool(&state, &address).await?;

    Ok(Json(PoolStateResponse {
        address: pool.address,
        current_tick: pool.tick_current,
        sqrt_price: pool.sqrt_price.to_string(),
        price,
        liquidity: pool.liquidity.to_string(),
        fee_growth_global_a: pool.fee_growth_global_a.to_string(),
        fee_growth_global_b: pool.fee_growth_global_b.to_string(),
        timestamp: Utc::now(),
    }))
}

/// Query of the pool history.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PoolHistoryQuery {
    /// Days of history, up to 90. Default: 7.
    #[param(minimum = 1, maximum = 90)]
    days: Option<u64>,
}

/// Get the hourly price and volume of a pool.
#[utoipa::path(
    get,
    path = "/pools/{address}/history",
    tag = "Pools",
    params(
        ("address" = String, Path, description = "Pool address"),
        PoolHistoryQuery
    ),
    responses(
        (status = 200, description = "History of the pool", body = PoolHistoryResponse),
        (status = 404, description = "Pool not found", body = ErrorResponse),
        (status = 503, description = "Market data not available", body = ErrorResponse)
    )
)]
pub async fn get_pool_history(
    State(state): State<AppState>,
    Path(address): Path<String>,
    Query(query): Query<PoolHistoryQuery>,
) -> ApiResult<Json<PoolHistoryResponse>> {
    let days = query.days.unwrap_or(7);
    if !(1..=90).contains(&days) {
        return Err(ApiError::Validation("days must be between 1 and 90".into()));
    }
    let (pool, _, _) = read_pool(&state, &address).await?;
    let now = u64::try_from(Utc::now().timestamp()).unwrap_or_default();
    let history = state
        .history
        .get_pool_history(
            &address,
            &pool.token_mint_a.to_string(),
            now.saturating_sub(days * 24 * HOUR),
            now,
        )
        .await
        .map_err(ApiError::from_chain)?;

    Ok(Json(PoolHistoryResponse {
        symbol_a: history.symbol_a,
        symbol_b: history.symbol_b,
        hours: history
            .candles
            .into_iter()
            .filter_map(|candle| {
                Some(PoolHour {
                    time: DateTime::from_timestamp(i64::try_from(candle.timestamp).ok()?, 0)?,
                    price: candle.close,
                    volume: candle.volume_b,
                })
            })
            .collect(),
    }))
}
