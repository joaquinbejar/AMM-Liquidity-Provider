//! Value objects for the domain.

/// Amount value object.
pub mod amount;
/// Percentage value object.
pub mod percentage;
/// Price value object.
pub mod price;
/// Price range value object.
pub mod price_range;
/// Simulation result value object.
pub mod simulation_result;
/// Raw token amount value object.
pub mod token_amount;
/// Common value object types.
mod types;
/// Types for fee rates, ticks, dollars and lamports.
pub mod units;

pub use token_amount::TokenAmount;
pub use types::{FeeEarnings, ImpermanentLossResult, PoolMetrics, RiskMetrics, VolatilityEstimate};
pub use units::{FeeRate, Lamports, Tick, Usd};
