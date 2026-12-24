//! Market data providers for fetching price history.
//!
//! This module provides different data sources for historical price data,
//! including API providers and file-based providers.

mod birdeye;
/// CSV provider module for file-based data loading.
pub mod csv_provider;
/// GeckoTerminal provider for pool history.
pub mod geckoterminal;
/// Jupiter Price API provider.
pub mod jupiter;
mod mock;
/// Orca API provider for pool statistics.
pub mod orca_pools;

pub use birdeye::BirdeyeProvider;
pub use csv_provider::CsvProvider;
pub use geckoterminal::{GeckoTerminalProvider, PoolCandle, PoolHistory};
pub use jupiter::JupiterProvider;
pub use mock::MockMarketDataProvider;
pub use orca_pools::{OrcaPool, OrcaPoolPeriods, OrcaPoolStats, OrcaPoolsProvider, OrcaToken};
