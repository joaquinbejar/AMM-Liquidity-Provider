//! Health check handlers.

use crate::metrics;
use crate::models::{CircuitBreakerStatus, ComponentHealth, HealthResponse, ServiceStatus};
use crate::state::AppState;
use axum::{
    Json,
    extract::State,
    http::{StatusCode, header},
    response::IntoResponse,
};
use clmm_lp_execution::prelude::CircuitState;
use std::time::Instant;

/// Start time for uptime calculation.
static START_TIME: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Initializes the start time.
pub fn init_start_time() {
    START_TIME.get_or_init(Instant::now);
}

/// Health check endpoint.
///
/// Returns the current health status of the service. The answer is always 200:
/// use the readiness probe to decide on the status code.
#[utoipa::path(
    get,
    path = "/health",
    tag = "Health",
    responses(
        (status = 200, description = "Service health status", body = HealthResponse)
    )
)]
pub async fn health_check(State(state): State<AppState>) -> Json<HealthResponse> {
    let uptime = START_TIME.get().map(|t| t.elapsed().as_secs()).unwrap_or(0);

    let circuit_state = state.circuit_breaker.state().await;
    let circuit_status = match circuit_state {
        CircuitState::Closed => CircuitBreakerStatus::Closed,
        CircuitState::Open => CircuitBreakerStatus::Open,
        CircuitState::HalfOpen => CircuitBreakerStatus::HalfOpen,
    };

    // Check RPC health
    let (rpc, database) = tokio::join!(state.is_rpc_healthy(), state.strategies.is_healthy());

    let status = if !rpc || database == Some(false) {
        ServiceStatus::Unhealthy
    } else if circuit_state == CircuitState::Closed {
        ServiceStatus::Healthy
    } else {
        ServiceStatus::Degraded
    };

    Json(HealthResponse {
        status,
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_secs: uptime,
        components: ComponentHealth {
            rpc,
            database,
            leader: state.supervisor.is_leader(),
            circuit_breaker: circuit_status,
        },
    })
}

/// Liveness probe endpoint.
///
/// Simple endpoint that returns 200 if the service is running.
#[utoipa::path(
    get,
    path = "/health/live",
    tag = "Health",
    responses(
        (status = 200, description = "Service is alive")
    )
)]
pub async fn liveness() -> &'static str {
    "OK"
}

/// Readiness probe endpoint.
///
/// Returns 200 if the RPC and the database, if there is one, answer.
#[utoipa::path(
    get,
    path = "/health/ready",
    tag = "Health",
    responses(
        (status = 200, description = "Service is ready"),
        (status = 503, description = "Service is not ready")
    )
)]
pub async fn readiness(
    State(state): State<AppState>,
) -> Result<&'static str, (StatusCode, &'static str)> {
    let (rpc, database) = tokio::join!(state.is_rpc_healthy(), state.strategies.is_healthy());
    if rpc && database != Some(false) {
        Ok("OK")
    } else {
        Err((StatusCode::SERVICE_UNAVAILABLE, "NOT READY"))
    }
}

/// Metrics endpoint, for Prometheus.
#[utoipa::path(
    get,
    path = "/metrics",
    tag = "Health",
    responses(
        (status = 200, description = "Metrics in the text format of Prometheus",
            body = String, content_type = "text/plain")
    )
)]
pub async fn get_metrics(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        metrics::render(&state).await,
    )
}
