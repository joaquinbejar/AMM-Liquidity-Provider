//! Route definitions.

use crate::auth::{AuthState, Role, RoleGuard, require_role};
use crate::handlers;
use crate::state::AppState;
use crate::websocket;
use axum::{
    Router, middleware,
    routing::{delete, get, post, put},
};

/// Creates the API router with all routes.
///
/// Everything except the health probes requires the role of its group, so no
/// router can be built without access control.
pub fn create_router(state: AppState) -> Router {
    let auth = AuthState::new(state.config.auth.clone());
    let guard = |role| {
        middleware::from_fn_with_state(
            RoleGuard {
                auth: auth.clone(),
                role,
            },
            require_role,
        )
    };

    let public = Router::new()
        .route("/health", get(handlers::health_check))
        .route("/health/live", get(handlers::liveness))
        .route("/health/ready", get(handlers::readiness));

    let read = Router::new()
        .route("/metrics", get(handlers::get_metrics))
        .route("/positions", get(handlers::list_positions))
        .route("/positions/{address}", get(handlers::get_position))
        .route("/positions/{address}/pnl", get(handlers::get_position_pnl))
        .route("/operations", get(handlers::list_operations))
        .route("/operations/{id}", get(handlers::get_operation))
        .route("/strategies", get(handlers::list_strategies))
        .route("/strategies/{id}", get(handlers::get_strategy))
        .route(
            "/strategies/{id}/performance",
            get(handlers::get_strategy_performance),
        )
        .route(
            "/strategies/{id}/results",
            get(handlers::list_strategy_results),
        )
        .route(
            "/strategies/{id}/decisions",
            get(handlers::list_strategy_decisions),
        )
        .route("/pools", get(handlers::list_pools))
        .route("/pools/{address}", get(handlers::get_pool))
        .route("/pools/{address}/state", get(handlers::get_pool_state))
        .route("/pools/{address}/history", get(handlers::get_pool_history))
        .route(
            "/analytics/portfolio",
            get(handlers::get_portfolio_analytics),
        )
        .route("/analytics/simulate", post(handlers::run_simulation))
        .route("/ws/positions", get(websocket::positions_ws))
        .route("/ws/alerts", get(websocket::alerts_ws))
        .route_layer(guard(Role::ReadOnly));

    let execute = Router::new()
        .route("/positions", post(handlers::open_position))
        .route("/positions/{address}", delete(handlers::close_position))
        .route("/positions/close-all", post(handlers::close_all_positions))
        .route(
            "/positions/{address}/increase",
            post(handlers::increase_position),
        )
        .route(
            "/positions/{address}/decrease",
            post(handlers::decrease_position),
        )
        .route("/positions/{address}/collect", post(handlers::collect_fees))
        .route(
            "/positions/{address}/rebalance",
            post(handlers::rebalance_position),
        )
        .route("/operations/{id}/retry", post(handlers::retry_operation))
        .route("/strategies", post(handlers::create_strategy))
        .route("/strategies/{id}", put(handlers::update_strategy))
        .route("/strategies/{id}", delete(handlers::delete_strategy))
        .route("/strategies/{id}/start", post(handlers::start_strategy))
        .route("/strategies/{id}/stop", post(handlers::stop_strategy))
        .route_layer(guard(Role::Execute));

    public.merge(read).merge(execute).with_state(state)
}

/// Creates the API router with versioning prefix.
pub fn create_versioned_router(state: AppState) -> Router {
    Router::new().nest("/api/v1", create_router(state))
}
