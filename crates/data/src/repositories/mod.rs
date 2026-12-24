//! Repository implementations for database persistence.
//!
//! This module provides repository patterns for storing and retrieving
//! simulation data, pool configurations, and price history.

mod baseline_repository;
mod database;
mod leader_lock;
mod operation_repository;
mod pool_repository;
mod price_repository;
mod simulation_repository;
mod strategy_repository;

pub use baseline_repository::BaselineRepository;
pub use database::Database;
pub use leader_lock::LeaderLock;
pub use operation_repository::{OperationRecord, OperationRepository};
pub use pool_repository::{PoolRecord, PoolRepository};
pub use price_repository::{PriceRecord, PriceRepository};
pub use simulation_repository::{
    OptimizationRecord, SimulationRecord, SimulationRepository, SimulationResultRecord,
};
pub use strategy_repository::{StrategyRecord, StrategyRepository};
