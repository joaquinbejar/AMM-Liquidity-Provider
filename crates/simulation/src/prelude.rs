//! Prelude module for convenient imports.
//!
//! This module re-exports the most commonly used types from the crate.
//!
//! # Example
//!
//! ```rust
//! use clmm_lp_simulation::prelude::*;
//! ```

// Engine
pub use crate::engine::{SimulationError, SimulationOutcome, simulate};

// Events
pub use crate::event::{EventData, EventLog, SimulationEvent, SimulationEventType};

// Liquidity models
pub use crate::liquidity::{ConstantLiquidity, HistoricalLiquidity, LiquidityModel};

// Monte Carlo
pub use crate::monte_carlo::{AggregateResult, MonteCarlo};

// Price paths
pub use crate::price_path::GeometricBrownianMotion;

// Configuration and results
pub use crate::state::{SimulationConfig, SimulationSummary};

// Strategies
pub use crate::strategies::{
    ILLimitStrategy, PeriodicRebalance, RebalanceAction, RebalanceReason, RebalanceStrategy,
    StaticRange, StrategyContext, ThresholdRebalance,
};

// Volume models
pub use crate::volume::{ConstantVolume, HistoricalVolume, VolumeModel};
