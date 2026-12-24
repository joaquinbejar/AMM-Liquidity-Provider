//! Strategy execution for automated position management.
//!
//! Decides what to do with each position, checks that a rebalance is worth its
//! cost, and leaves the execution to the operator.

mod decision;
mod executor;
mod payback;
mod types;

pub use decision::*;
pub use executor::*;
pub use payback::{FeeGrowth, PaybackCheck, RebalancePrices};
pub use types::Decision;
