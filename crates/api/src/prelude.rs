//! Prelude module for convenient imports.
//!
//! This module re-exports the most commonly used types from the crate.
//!
//! # Example
//!
//! ```rust
//! use clmm_lp_api::prelude::*;
//! ```

// Error types
pub use crate::error::{ApiError, ApiResult, ErrorResponse};

// Models
pub use crate::models::{
    ActionResponse, CircuitBreakerStatus, CloseAllResponse, CloseFailure, ComponentHealth,
    CreateStrategyRequest, DecisionResponse, DecreaseRequest, HealthResponse, IncreaseRequest,
    ListDecisionsResponse, ListOperationsResponse, ListPoolsResponse, ListPositionsResponse,
    ListStrategiesResponse, MessageResponse, OpenPositionRequest, OperationResponse, PnLResponse,
    PoolResponse, PoolStateResponse, PortfolioAnalyticsResponse, PositionResponse, PositionStatus,
    RealizedPnLResponse, RebalanceRequest, RepeatableDecreaseRequest, ServiceStatus,
    SimulationRequest, SimulationResponse, StrategyParameters, StrategyPerformanceResponse,
    StrategyResponse, StrategyResultsResponse, StrategyType, SuccessResponse, TokenResponse,
};

// Server
pub use crate::server::{ApiServer, DatabaseConfig, ServerConfig, shutdown_signal};

// State
pub use crate::state::{AlertUpdate, ApiConfig, AppState, ExecutionConfig, PositionUpdate};

// Tracking
pub use crate::tracking::TrackingConfig;

// Middleware
pub use crate::middleware::{RateLimit, RateLimiter};

// Routes
pub use crate::routes::{create_router, create_versioned_router};

// Strategies
pub use crate::store::{DecisionStore, StoreError, Strategy, StrategyStore};
pub use crate::supervisor::Supervisor;

// Authentication
pub use crate::auth::{AuthConfig, AuthConfigError, AuthError, AuthState, Claims, Role};

// OpenAPI
pub use crate::openapi::ApiDoc;
