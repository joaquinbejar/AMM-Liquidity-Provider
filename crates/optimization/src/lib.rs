//! Optimization algorithms and strategies.

/// Prelude module for convenient imports.
pub mod prelude;

/// Optimization constraints.
pub mod constraints;
/// Market conditions shared by all the candidates.
pub mod market;
/// Optimization objectives.
pub mod objective;
/// Rebalancing strategy optimization.
pub mod parameter_optimizer;
/// Range optimization logic.
pub mod range_optimizer;
/// Rebalancing strategies to choose from.
pub mod strategy_choice;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
