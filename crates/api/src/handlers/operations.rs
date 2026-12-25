//! Operation handlers.

use crate::error::{ApiError, ApiResult, ErrorResponse};
use crate::models::{ActionResponse, ListOperationsResponse, OperationResponse};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

/// Parameters of the list of operations.
#[derive(Debug, Deserialize, IntoParams)]
pub struct OperationsQuery {
    /// Maximum number of operations, up to 200. Default: 50.
    pub limit: Option<u32>,
}

/// List the last operations.
#[utoipa::path(
    get,
    path = "/operations",
    tag = "Operations",
    params(OperationsQuery),
    responses(
        (status = 200, description = "Last operations, newest first",
            body = ListOperationsResponse),
        (status = 503, description = "Database not available", body = ErrorResponse)
    )
)]
pub async fn list_operations(
    State(state): State<AppState>,
    Query(query): Query<OperationsQuery>,
) -> ApiResult<Json<ListOperationsResponse>> {
    let limit = query.limit.unwrap_or(50).min(200);
    let operations = state.operator.store().recent(limit).await;
    let operations = operations.map_err(ApiError::from_store)?;
    Ok(Json(ListOperationsResponse {
        operations: operations.iter().map(OperationResponse::from).collect(),
    }))
}

/// Get an operation.
#[utoipa::path(
    get,
    path = "/operations/{id}",
    tag = "Operations",
    params(
        ("id" = String, Path, description = "Operation ID")
    ),
    responses(
        (status = 200, description = "Operation", body = OperationResponse),
        (status = 404, description = "Operation not found", body = ErrorResponse)
    )
)]
pub async fn get_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<OperationResponse>> {
    let not_found = || ApiError::not_found("Operation not found");
    let id: Uuid = id.parse().map_err(|_| not_found())?;
    let operation = state.operator.store().get(id).await;
    let operation = operation
        .map_err(ApiError::from_store)?
        .ok_or_else(not_found)?;
    Ok(Json(OperationResponse::from(&operation)))
}

/// Continue a rebalance that failed after closing its position. It opens the new one
/// with the tokens that it left in the wallet.
#[utoipa::path(
    post,
    path = "/operations/{id}/retry",
    tag = "Operations",
    params(
        ("id" = String, Path, description = "Operation ID")
    ),
    responses(
        (status = 202, description = "Operation started again", body = ActionResponse),
        (status = 404, description = "Operation not found", body = ErrorResponse),
        (status = 422, description = "It cannot continue", body = ErrorResponse)
    )
)]
pub async fn retry_operation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<(StatusCode, Json<ActionResponse>)> {
    let not_found = || ApiError::not_found("Operation not found");
    let id: Uuid = id.parse().map_err(|_| not_found())?;
    let found = state.operator.store().get(id).await;
    found.map_err(ApiError::from_store)?.ok_or_else(not_found)?;
    let operation = state.operator.retry(id).await?;
    state.supervisor.wake();

    Ok((
        StatusCode::ACCEPTED,
        Json(ActionResponse {
            message: format!("Operation {} started again", operation.request.kind()),
            operation: Some(OperationResponse::from(&operation)),
        }),
    ))
}
