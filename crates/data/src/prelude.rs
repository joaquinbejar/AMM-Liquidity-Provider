//! Prelude module for convenient imports.
//!
//! This module re-exports the most commonly used types from the crate.
//!
//! # Example
//!
//! ```rust
//! use clmm_lp_data::prelude::*;
//! ```

// Traits
pub use crate::MarketDataProvider;

// Cache
pub use crate::cache::{
    Cache, CacheEntry, CacheKeyBuilder, CachedProvider, FileCache, MemoryCache,
};

// Pool market
pub use crate::pool_market::{Costs, HOUR, PoolMarket, annual_volatility};

// Pool state
pub use crate::pool_state::{PoolStateHistory, PoolStateSnapshot};

// Providers
pub use crate::providers::csv_provider::write_candles_to_csv;
pub use crate::providers::{
    BirdeyeProvider, CsvProvider, GeckoTerminalProvider, JupiterProvider, MockMarketDataProvider,
    OrcaPool, OrcaPoolPeriods, OrcaPoolStats, OrcaPoolsProvider, OrcaToken, PoolCandle,
    PoolHistory,
};

// Database repositories
pub use crate::repositories::{
    BaselineRepository, Database, DecisionRepository, LeaderLock, LiquidityRepository,
    OperationRecord, OperationRepository, OptimizationRecord, PoolRecord, PoolRepository,
    PriceRecord, PriceRepository, SimulationRecord, SimulationRepository, SimulationResultRecord,
    StrategyRecord, StrategyRepository,
};

// In-memory repository
pub use crate::repository::{SimulationDataRepository, SimulationDataRepositoryBuilder};

// Time series
pub use crate::timeseries::{OhlcvCandle, TimeSeries};
