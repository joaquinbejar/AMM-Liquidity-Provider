//! Prelude module for convenient imports.
//!
//! This module re-exports the most commonly used types from the crate.
//!
//! # Example
//!
//! ```rust
//! use clmm_lp_optimization::prelude::*;
//! ```

// Constraints
pub use crate::constraints::{OptimizationConstraints, PositionConstraints, RebalanceConstraints};

// Market
pub use crate::market::Market;

// Objective functions
pub use crate::objective::{
    CompositeObjective, CompositeWeights, MaximizeFees, MaximizeNetPnL, MaximizeSharpeRatio,
    MaximizeTimeInRange, MinimizeIL, ObjectiveFunction, RiskAdjustedReturn,
};

// Optimizers
pub use crate::parameter_optimizer::{ParameterOptimizer, StrategyCandidate};
pub use crate::range_optimizer::{RangeCandidate, RangeOptimizer};
pub use crate::strategy_choice::StrategyChoice;
