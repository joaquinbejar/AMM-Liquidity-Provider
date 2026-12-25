//! OpenAPI documentation configuration.
//!
//! Provides Swagger UI and OpenAPI spec generation using utoipa.

use crate::handlers;
use crate::models::{
    ActionResponse, CloseAllResponse, CreateStrategyRequest, DecreaseRequest, HealthResponse,
    IncreaseRequest, ListDecisionsResponse, ListOperationsResponse, ListPoolsResponse,
    ListPositionsResponse, ListStrategiesResponse, MessageResponse, OpenPositionRequest,
    OperationResponse, PnLResponse, PoolResponse, PoolStateResponse, PortfolioAnalyticsResponse,
    PositionResponse, RebalanceRequest, RepeatableDecreaseRequest, SimulationRequest,
    SimulationResponse, StrategyPerformanceResponse, StrategyResponse, StrategyResultsResponse,
};
use utoipa::OpenApi;

/// OpenAPI documentation structure.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "CLMM LP Strategy Optimizer API",
        version = env!("CARGO_PKG_VERSION"),
        description = "REST API for the CLMM Liquidity Provider Strategy Optimizer. \
                       Provides endpoints for position management, strategy automation, \
                       pool analysis, and portfolio analytics.",
        license(
            name = "MIT OR Apache-2.0",
            url = "https://github.com/joaquinbejar/CLMM-Liquidity-Provider"
        ),
        contact(
            name = "Joaquín Béjar García",
            email = "jb@taunais.com"
        )
    ),
    servers(
        (url = "/api/v1", description = "API v1")
    ),
    tags(
        (name = "Health", description = "Health check and metrics endpoints"),
        (name = "Positions", description = "LP position management"),
        (name = "Operations", description = "Changes of positions, and their state"),
        (name = "Strategies", description = "Automated strategy management"),
        (name = "Pools", description = "Pool information and state"),
        (name = "Analytics", description = "Portfolio analytics and simulations")
    ),
    paths(
        // Health endpoints
        handlers::health_check,
        handlers::liveness,
        handlers::readiness,
        handlers::get_metrics,
        // Position endpoints
        handlers::list_positions,
        handlers::get_position,
        handlers::open_position,
        handlers::increase_position,
        handlers::decrease_position,
        handlers::close_position,
        handlers::close_all_positions,
        handlers::collect_fees,
        handlers::rebalance_position,
        handlers::get_position_pnl,
        // Operation endpoints
        handlers::list_operations,
        handlers::get_operation,
        handlers::retry_operation,
        // Strategy endpoints
        handlers::list_strategies,
        handlers::get_strategy,
        handlers::create_strategy,
        handlers::update_strategy,
        handlers::delete_strategy,
        handlers::start_strategy,
        handlers::stop_strategy,
        handlers::get_strategy_performance,
        handlers::list_strategy_results,
        handlers::list_strategy_decisions,
        // Pool endpoints
        handlers::list_pools,
        handlers::get_pool,
        handlers::get_pool_state,
        handlers::get_pool_history,
        // Analytics endpoints
        handlers::get_portfolio_analytics,
        handlers::run_simulation,
    ),
    components(
        schemas(
            // Health
            HealthResponse,
            // Positions
            ListPositionsResponse,
            PositionResponse,
            PnLResponse,
            OpenPositionRequest,
            IncreaseRequest,
            DecreaseRequest,
            RepeatableDecreaseRequest,
            RebalanceRequest,
            ActionResponse,
            CloseAllResponse,
            MessageResponse,
            // Operations
            ListOperationsResponse,
            OperationResponse,
            // Strategies
            ListStrategiesResponse,
            StrategyResponse,
            StrategyPerformanceResponse,
            StrategyResultsResponse,
            ListDecisionsResponse,
            CreateStrategyRequest,
            // Pools
            ListPoolsResponse,
            PoolResponse,
            PoolStateResponse,
            // Analytics
            PortfolioAnalyticsResponse,
            SimulationRequest,
            SimulationResponse,
        )
    ),
    modifiers(&SecurityAddon),
    security(("api_key" = []), ("bearer_auth" = []))
)]
pub struct ApiDoc;

/// Security addon for OpenAPI.
struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "api_key",
                utoipa::openapi::security::SecurityScheme::ApiKey(
                    utoipa::openapi::security::ApiKey::Header(
                        utoipa::openapi::security::ApiKeyValue::new("X-API-Key"),
                    ),
                ),
            );
            components.add_security_scheme(
                "bearer_auth",
                utoipa::openapi::security::SecurityScheme::Http(
                    utoipa::openapi::security::HttpBuilder::new()
                        .scheme(utoipa::openapi::security::HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .build(),
                ),
            );
        }
    }
}

/// Returns the OpenAPI specification as JSON.
///
/// # Errors
/// Returns an error if it cannot be serialized.
pub fn openapi_json() -> serde_json::Result<String> {
    ApiDoc::openapi().to_pretty_json()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_openapi_generation() {
        let json = openapi_json().unwrap();
        assert!(json.contains("CLMM LP Strategy Optimizer API"));
        assert!(json.contains("/analytics/simulate"));
    }
}
