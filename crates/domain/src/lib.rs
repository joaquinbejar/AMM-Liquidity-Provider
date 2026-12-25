//! Domain models and logic for the CLMM Liquidity Provider.

/// Prelude module for convenient imports.
pub mod prelude;

pub mod entities;
/// Enumerations used across the domain.
pub mod enums;
/// Mathematical functions and utilities.
pub mod math;
/// Metrics for analysis.
pub mod metrics;
pub mod value_objects;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
