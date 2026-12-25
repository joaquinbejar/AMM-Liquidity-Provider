//! Live execution engine and transaction management.
//!
//! This crate provides functionality for live position management:
//! - Position monitoring with real-time PnL tracking
//! - Alert system with configurable rules
//! - Wallet management for transaction signing
//! - A single path to send transactions
//! - Operations that can be resumed
//! - Automated strategy execution
//! - Emergency controls and circuit breaker
//! - Real-time account updates

/// Prelude module for convenient imports.
pub mod prelude;

/// Alert system.
pub mod alerts;
/// Emergency controls and circuit breaker.
pub mod emergency;
/// Error types.
pub mod error;
/// Position monitoring.
pub mod monitor;
/// Changes of positions, saved after each step.
pub mod operations;
/// Scheduler for strategy timing.
pub mod scheduler;
/// Strategy execution.
pub mod strategy;
/// Real-time account updates.
pub mod sync;
/// The only way to send transactions.
pub mod transaction;
/// Wallet management.
pub mod wallet;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
