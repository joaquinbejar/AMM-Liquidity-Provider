//! Position handlers.
//!
//! Changes are operations: the request only starts them, and the replica that
//! leads executes them. In dry run, their first transaction is only simulated.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{
    ActionResponse, CloseAllResponse, CloseFailure, DEFAULT_SLIPPAGE_BPS, IncreaseRequest,
    ListPositionsResponse, OpenPositionRequest, OperationResponse, PnLResponse, PositionResponse,
    RebalanceRequest, RepeatableDecreaseRequest,
};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use clmm_lp_execution::prelude::{MonitoredPosition, Operation, OperationRequest};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use solana_sdk::pubkey::Pubkey;
use std::time::Duration;
use tracing::{error, info, warn};
use uuid::Uuid;

type ActionResult = ApiResult<(StatusCode, Json<ActionResponse>)>;

async fn find(state: &AppState, address: &str) -> ApiResult<MonitoredPosition> {
    let address = parse_address(address)?;
    state
        .monitor
        .get_position(&address)
        .await
        .ok_or_else(|| ApiError::not_found("Position not found"))
}

fn parse_address(address: &str) -> ApiResult<Pubkey> {
    address
        .parse()
        .map_err(|_| ApiError::bad_request("Invalid address"))
}

/// Starts an operation, or simulates it in dry run.
async fn execute(
    state: &AppState,
    owner: Option<Pubkey>,
    id: Option<Uuid>,
    request: &OperationRequest,
    slippage_bps: u16,
    reason: &str,
) -> ApiResult<Option<Operation>> {
    let owner = owner.ok_or_else(|| {
        ApiError::Validation("the wallet of the operation is not known".to_string())
    })?;
    if state.dry_run {
        let simulation = state.operator.check(&owner, request, slippage_bps).await?;
        info!(
            kind = request.kind(),
            compute_units = simulation.compute_units,
            "Operation simulated"
        );
        return Ok(None);
    }
    if state.operator.wallet() != Some(owner) {
        return Err(ApiError::Validation(
            "the position belongs to another wallet".to_string(),
        ));
    }
    let operation = state
        .operator
        .submit(
            id.unwrap_or_else(Uuid::new_v4),
            request,
            slippage_bps,
            reason.to_string(),
        )
        .await?;
    state.supervisor.wake();
    Ok(Some(operation))
}

fn answer(request: &OperationRequest, operation: Option<&Operation>) -> ActionResult {
    let kind = request.kind();
    let (status, message) = match (operation, request) {
        (Some(_), _) => (StatusCode::ACCEPTED, format!("Operation {kind} started")),
        (None, OperationRequest::Rebalance { .. }) => (
            StatusCode::OK,
            "[DRY-RUN] The close would work. The next steps depend on it".to_string(),
        ),
        (None, _) => (StatusCode::OK, format!("[DRY-RUN] The {kind} would work")),
    };
    let response = ActionResponse {
        message,
        operation: operation.map(OperationResponse::from),
    };
    Ok((status, Json(response)))
}

async fn change(
    state: &AppState,
    position: &MonitoredPosition,
    id: Option<Uuid>,
    request: OperationRequest,
    slippage_bps: u16,
) -> ActionResult {
    let owner = position.on_chain.owner;
    let operation = execute(state, owner, id, &request, slippage_bps, "API").await?;
    answer(&request, operation.as_ref())
}

/// List all positions.
#[utoipa::path(
    get,
    path = "/positions",
    tag = "Positions",
    responses(
        (status = 200, description = "List of positions", body = ListPositionsResponse)
    )
)]
pub async fn list_positions(
    State(state): State<AppState>,
) -> ApiResult<Json<ListPositionsResponse>> {
    let positions = state.monitor.get_positions().await;

    let responses: Vec<PositionResponse> = positions.iter().map(PositionResponse::from).collect();

    Ok(Json(ListPositionsResponse {
        total: responses.len(),
        positions: responses,
    }))
}

/// Get a specific position.
#[utoipa::path(
    get,
    path = "/positions/{address}",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    responses(
        (status = 200, description = "Position details", body = PositionResponse),
        (status = 404, description = "Position not found")
    )
)]
pub async fn get_position(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ApiResult<Json<PositionResponse>> {
    Ok(Json(PositionResponse::from(&find(&state, &address).await?)))
}

/// Open a new position.
#[utoipa::path(
    post,
    path = "/positions",
    tag = "Positions",
    request_body = OpenPositionRequest,
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn open_position(
    State(state): State<AppState>,
    Json(body): Json<OpenPositionRequest>,
) -> ActionResult {
    let request = OperationRequest::Open {
        pool: parse_address(&body.pool_address)?,
        tick_lower: body.tick_lower,
        tick_upper: body.tick_upper,
        max_a: body.amount_a,
        max_b: body.amount_b,
    };
    let owner = state
        .operator
        .wallet()
        .or_else(|| state.monitor.wallets().first().copied());
    let slippage = body.slippage_tolerance_bps;
    let operation = execute(&state, owner, body.operation_id, &request, slippage, "API").await?;
    answer(&request, operation.as_ref())
}

/// Add liquidity to a position.
#[utoipa::path(
    post,
    path = "/positions/{address}/increase",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    request_body = IncreaseRequest,
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 404, description = "Position not found", body = ErrorResponse),
        (status = 409, description = "Another operation is changing the position",
            body = ErrorResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn increase_position(
    State(state): State<AppState>,
    Path(address): Path<String>,
    Json(body): Json<IncreaseRequest>,
) -> ActionResult {
    let position = find(&state, &address).await?;
    let request = OperationRequest::Increase {
        position: position.address,
        max_a: body.amount_a,
        max_b: body.amount_b,
    };
    let slippage = body.slippage_tolerance_bps;
    change(&state, &position, body.operation_id, request, slippage).await
}

/// Remove part of the liquidity of a position.
#[utoipa::path(
    post,
    path = "/positions/{address}/decrease",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    request_body = RepeatableDecreaseRequest,
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 404, description = "Position not found", body = ErrorResponse),
        (status = 409, description = "Another operation is changing the position",
            body = ErrorResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn decrease_position(
    State(state): State<AppState>,
    Path(address): Path<String>,
    Json(body): Json<RepeatableDecreaseRequest>,
) -> ActionResult {
    let position = find(&state, &address).await?;
    let request = OperationRequest::Decrease {
        position: position.address,
        liquidity: share(position.on_chain.liquidity, body.decrease.liquidity_pct)?,
    };
    let slippage = body.decrease.slippage_tolerance_bps;
    change(&state, &position, body.operation_id, request, slippage).await
}

/// Calculates a percentage of the liquidity.
fn share(liquidity: u128, percent: Decimal) -> ApiResult<u128> {
    if percent <= Decimal::ZERO || percent > Decimal::ONE_HUNDRED {
        return Err(ApiError::Validation(
            "liquidity_pct must be more than 0 and at most 100".to_string(),
        ));
    }
    // In millionths, that is exact for 100%
    let millionths = (percent * Decimal::from(10_000)).to_u128().unwrap_or(0);
    Ok(liquidity / 1_000_000 * millionths + liquidity % 1_000_000 * millionths / 1_000_000)
}

/// Withdraw everything and close a position.
#[utoipa::path(
    delete,
    path = "/positions/{address}",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 404, description = "Position not found", body = ErrorResponse),
        (status = 409, description = "Another operation is changing the position",
            body = ErrorResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn close_position(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ActionResult {
    let position = find(&state, &address).await?;
    let request = OperationRequest::Close {
        position: position.address,
    };
    change(&state, &position, None, request, DEFAULT_SLIPPAGE_BPS).await
}

/// Stop every strategy, and close every position of the wallet.
///
/// It uses the maximum slippage. An operation that is running ends with its position
/// closed, instead of what it was doing.
#[utoipa::path(
    post,
    path = "/positions/close-all",
    tag = "Positions",
    responses(
        (status = 200, description = "Dry run: it was simulated", body = CloseAllResponse),
        (status = 202, description = "Operations started", body = CloseAllResponse),
        (status = 503, description = "Database not available", body = ErrorResponse)
    )
)]
pub async fn close_all_positions(
    State(state): State<AppState>,
) -> ApiResult<(StatusCode, Json<CloseAllResponse>)> {
    // It must finish even if the client leaves, or the request takes too long
    tokio::spawn(close_all(state))
        .await
        .map_err(|_| ApiError::internal("The request was interrupted"))?
}

/// Longest wait for the positions of the chain, when closing all of them.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(15);

fn failure(position: Option<Pubkey>, error: impl std::fmt::Display) -> CloseFailure {
    CloseFailure {
        position_address: position.map(|p| p.to_string()),
        error: error.to_string(),
    }
}

/// Makes the running operations end with their position closed. Only the one of a
/// position, or all of them. A failure does not stop the others.
async fn close_running(
    state: &AppState,
    position: Option<Pubkey>,
) -> (Vec<Operation>, Vec<CloseFailure>) {
    let slippage = state.operator.limits().max_slippage_bps;
    let (mut closing, mut failed) = (Vec::new(), Vec::new());
    let running = match state.operator.store().running().await {
        Ok(running) => running,
        Err(e) => {
            error!(error = %format!("{e:#}"), "Cannot read the running operations");
            failed.push(failure(position, "cannot read the running operations"));
            return (closing, failed);
        }
    };
    for operation in running {
        let changes = operation.request.position();
        if position.is_some() && changes != position {
            continue;
        }
        match state.operator.close_instead(operation.id, slippage).await {
            Ok(operation) => closing.push(operation),
            Err(e) => {
                error!(operation = %operation.id, error = %format!("{e:#}"), "Cannot redirect it");
                let message = format!("operation {} cannot be changed", operation.id);
                failed.push(failure(changes, message));
            }
        }
    }
    if !closing.is_empty() {
        state.supervisor.wake();
    }
    (closing, failed)
}

/// Reads the positions of the chain: an operation can have just opened one.
async fn update_positions(state: &AppState) -> Result<(), CloseFailure> {
    let monitor = state.monitor.clone();
    // In its own task: a timeout must not interrupt it
    let update = tokio::spawn(async move { monitor.update_all().await });
    let error = match tokio::time::timeout(UPDATE_TIMEOUT, update).await {
        Ok(Ok(Ok(()))) => return Ok(()),
        Ok(Ok(Err(e))) => format!("{e:#}"),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "timeout".to_string(),
    };
    warn!(error, "Closing the positions that were already known");
    Err(failure(
        None,
        "cannot read all the positions now: one that was opened recently can be missing",
    ))
}

async fn close_all(state: AppState) -> ApiResult<(StatusCode, Json<CloseAllResponse>)> {
    warn!(dry_run = state.dry_run, "Closing every position");
    let mut stopped = 0;
    if !state.dry_run {
        for strategy in state.strategies.list().await? {
            if strategy.running && state.strategies.set_running(strategy.id, false).await? {
                stopped += 1;
            }
        }
        state.supervisor.wake();
    }

    let (mut closing, mut failed) = (Vec::new(), Vec::new());
    if !state.dry_run {
        // Also the ones that open a position that nobody has seen yet
        (closing, failed) = close_running(&state, None).await;
        failed.extend(update_positions(&state).await.err());
    }
    let slippage = state.operator.limits().max_slippage_bps;
    let wallet = state.operator.wallet();
    let mut positions = state.monitor.get_positions().await;
    positions.retain(|p| state.dry_run || p.on_chain.owner == wallet);
    positions.retain(|p| {
        let position = Some(p.address);
        !closing.iter().any(|o| o.request.position() == position)
    });
    let total = closing.len() + positions.len();
    let mut operations: Vec<_> = closing.iter().map(OperationResponse::from).collect();
    let mut works = 0;

    // One by one: this is the worst moment to reach the rate limit of the RPC
    for position in positions {
        let address = position.address;
        let request = OperationRequest::Close { position: address };
        let owner = position.on_chain.owner;
        match execute(&state, owner, None, &request, slippage, "close all").await {
            Ok(operation) => {
                works += 1;
                operations.extend(operation.as_ref().map(OperationResponse::from));
            }
            Err(e) if state.dry_run => failed.push(failure(Some(address), e)),
            Err(e) => {
                // A strategy can have started something in the meantime
                let (running, _) = close_running(&state, Some(address)).await;
                if running.is_empty() {
                    failed.retain(|f| f.position_address != Some(address.to_string()));
                    failed.push(failure(Some(address), e));
                }
                operations.extend(running.iter().map(OperationResponse::from));
            }
        }
    }

    let (status, message) = if state.dry_run {
        let message = format!("[DRY-RUN] {works} of {total} positions would be closed");
        (StatusCode::OK, message)
    } else {
        let message = format!(
            "Closing {} of {total} positions. {stopped} strategies stopped",
            operations.len()
        );
        (StatusCode::ACCEPTED, message)
    };
    Ok((
        status,
        Json(CloseAllResponse {
            message,
            operations,
            failed,
        }),
    ))
}

/// Collect the fees and rewards of a position.
#[utoipa::path(
    post,
    path = "/positions/{address}/collect",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 404, description = "Position not found", body = ErrorResponse),
        (status = 409, description = "Another operation is changing the position",
            body = ErrorResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn collect_fees(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ActionResult {
    let position = find(&state, &address).await?;
    let request = OperationRequest::Collect {
        position: position.address,
    };
    change(&state, &position, None, request, DEFAULT_SLIPPAGE_BPS).await
}

/// Move a position to another range: it closes it, swaps what is needed, and opens
/// a new one.
#[utoipa::path(
    post,
    path = "/positions/{address}/rebalance",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    request_body = RebalanceRequest,
    responses(
        (status = 200, description = "Dry run: it was simulated", body = ActionResponse),
        (status = 202, description = "Operation started", body = ActionResponse),
        (status = 404, description = "Position not found", body = ErrorResponse),
        (status = 409, description = "Another operation is changing the position",
            body = ErrorResponse),
        (status = 422, description = "A limit or the simulation rejects it", body = ErrorResponse)
    )
)]
pub async fn rebalance_position(
    State(state): State<AppState>,
    Path(address): Path<String>,
    Json(body): Json<RebalanceRequest>,
) -> ActionResult {
    let position = find(&state, &address).await?;
    let request = OperationRequest::Rebalance {
        position: position.address,
        tick_lower: body.new_tick_lower,
        tick_upper: body.new_tick_upper,
        // The user chose exactly this range
        follow_price: false,
    };
    let slippage = body.slippage_tolerance_bps;
    change(&state, &position, None, request, slippage).await
}

/// Get position PnL details.
#[utoipa::path(
    get,
    path = "/positions/{address}/pnl",
    tag = "Positions",
    params(
        ("address" = String, Path, description = "Position address")
    ),
    responses(
        (status = 200, description = "Position PnL", body = PnLResponse),
        (status = 404, description = "Position not found"),
        (status = 503, description = "Position has no prices yet")
    )
)]
pub async fn get_position_pnl(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> ApiResult<Json<PnLResponse>> {
    PnLResponse::from_pnl(&find(&state, &address).await?.pnl)
        .map(Json)
        .ok_or_else(|| ApiError::ServiceUnavailable("Position has no prices yet".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_of_the_liquidity_is_exact() {
        let percent = |value: &str| value.parse::<Decimal>().unwrap();

        assert_eq!(share(u128::MAX, percent("100")).unwrap(), u128::MAX);
        assert_eq!(share(1_001, percent("50")).unwrap(), 500);
        assert_eq!(share(1_000_000, percent("12.5")).unwrap(), 125_000);
        for wrong in ["0", "-1", "100.01"] {
            assert!(share(1, percent(wrong)).is_err());
        }
    }
}
