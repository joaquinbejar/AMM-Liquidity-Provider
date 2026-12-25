//! Protocol adapters and interfaces.
//!
//! This crate reads Orca Whirlpools pools and positions from Solana.

/// Prelude module for convenient imports.
pub mod prelude;

/// Orca protocol adapter.
pub mod orca;
/// RPC provider with health checks and fallback.
pub mod rpc;

/// Compiles the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeExamples;
