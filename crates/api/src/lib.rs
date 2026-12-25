//! REST API server and endpoints.
//!
//! This crate provides a REST API for the CLMM LP Strategy Optimizer:
//! - Position management endpoints
//! - Strategy configuration and execution
//! - Pool information and analytics
//! - Real-time WebSocket updates
//! - OpenAPI documentation with Swagger UI
//! - JWT and API key authentication

/// Prelude module for convenient imports.
pub mod prelude;

/// Authentication module.
pub mod auth;
/// Error types.
pub mod error;
/// Request handlers.
pub mod handlers;
/// Record of the liquidity of the pools.
pub mod liquidity;
/// Metrics for Prometheus.
pub mod metrics;
/// Middleware components.
pub mod middleware;
/// API request/response models.
pub mod models;
/// OpenAPI documentation.
pub mod openapi;
/// Wiring of the operations.
pub mod operations;
/// Statistics of the pools.
pub mod pool_directory;
/// Route definitions.
pub mod routes;
/// Server configuration and startup.
pub mod server;
/// Application state.
pub mod state;
/// Storage of the strategies.
pub mod store;
/// Meaning of the strategy settings.
mod strategy_settings;
/// Execution of the strategies.
pub mod supervisor;
/// Position tracking setup.
pub mod tracking;
/// WebSocket handlers.
pub mod websocket;

pub use auth::{AuthConfig, AuthConfigError, AuthError, AuthState, Claims, Role};
pub use error::ApiError;
pub use openapi::ApiDoc;
pub use server::{ApiServer, ServerConfig};
pub use state::AppState;
pub use tracking::TrackingConfig;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
