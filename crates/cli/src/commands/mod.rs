//! CLI command implementations.

pub mod backtest;
pub mod market;
pub mod optimize;

pub use backtest::{BacktestArgs, run_backtest};
pub use market::{AnalyzeArgs, MarketDataArgs, run_analyze, run_market_data};
pub use optimize::{OptimizeArgs, run_optimize};

use anyhow::Result;
use clmm_lp_data::prelude::{Costs, GeckoTerminalProvider, HOUR, PoolMarket};
use clmm_lp_protocols::prelude::{RpcConfig, RpcProvider, WhirlpoolReader};
use rust_decimal::Decimal;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Costs of changing a position.
#[derive(Debug, Clone, Copy, clap::Args)]
pub struct CostArgs {
    /// Transaction cost of each rebalance, in token B
    #[arg(long, default_value = "0.1")]
    pub tx_cost: Decimal,

    /// Slippage of the rebalance swaps (0.001 is 0.1%)
    #[arg(long, default_value = "0.001")]
    pub slippage: Decimal,
}

impl From<CostArgs> for Costs {
    fn from(args: CostArgs) -> Self {
        Self {
            transaction: args.tx_cost,
            slippage: args.slippage,
        }
    }
}

/// Reads a pool and its last hours, with the RPC of `SOLANA_RPC_URL`.
async fn load_market(pool: &str, hours: u64) -> Result<PoolMarket> {
    let rpc = std::env::var("SOLANA_RPC_URL").map_or_else(|_| RpcConfig::default(), RpcConfig::new);
    let reader = WhirlpoolReader::new(Arc::new(RpcProvider::new(rpc)));
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let start = now.saturating_sub(hours * HOUR);
    PoolMarket::load(&reader, &GeckoTerminalProvider::new(), pool, start, now).await
}
