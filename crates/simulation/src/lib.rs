//! Simulation engine for backtesting strategies.

/// Prelude module for convenient imports.
pub mod prelude;

/// Simulation engine implementation.
pub mod engine;
/// Event definitions.
pub mod event;
/// Liquidity modeling.
pub mod liquidity;
/// Monte Carlo simulation logic.
pub mod monte_carlo;
/// Price path generation.
pub mod price_path;
/// Configuration and results.
pub mod state;
/// Rebalancing strategies.
pub mod strategies;
/// Volume modeling.
pub mod volume;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
