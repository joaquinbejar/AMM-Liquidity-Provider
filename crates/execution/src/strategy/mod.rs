//! Strategy execution for automated position management.
//!
//! Decides what to do with each position, checks that a rebalance is worth its
//! cost, and leaves the execution to the operator.

mod decision;
mod executor;
mod journal;
mod payback;
mod types;

pub use decision::*;
pub use executor::*;
pub use journal::{DecisionRecord, MemoryJournal, Outcome, StrategyJournal};
pub use payback::{FeeGrowth, PaybackCheck, RebalancePrices, rewards_per_hour};
pub use types::Decision;
