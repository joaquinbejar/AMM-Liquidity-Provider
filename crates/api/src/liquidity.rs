//! Records the active liquidity of the pools, for the backtests.

use crate::store::StrategyStore;
use chrono::{DateTime, Timelike, Utc};
use clmm_lp_data::prelude::LiquidityRepository;
use clmm_lp_execution::prelude::PositionMonitor;
use clmm_lp_protocols::prelude::{RpcProvider, WhirlpoolReader};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::time::{MissedTickBehavior, interval};
use tracing::{debug, warn};

/// Time between checks. Each pool is only read once per hour, or again after a failure.
const INTERVAL: Duration = Duration::from_secs(60);

/// Saves, once per hour, the liquidity of the pools with a strategy or a position.
pub struct LiquidityRecorder {
    records: LiquidityRepository,
    pools: WhirlpoolReader,
    strategies: Arc<StrategyStore>,
    monitor: Arc<PositionMonitor>,
    leader: Arc<AtomicBool>,
}

impl LiquidityRecorder {
    /// Creates a recorder. It only works while `leader` is set.
    #[must_use]
    pub fn new(
        records: LiquidityRepository,
        provider: Arc<RpcProvider>,
        strategies: Arc<StrategyStore>,
        monitor: Arc<PositionMonitor>,
        leader: Arc<AtomicBool>,
    ) -> Self {
        Self {
            records,
            pools: WhirlpoolReader::new(provider),
            strategies,
            monitor,
            leader,
        }
    }

    /// Records the pools. It never returns.
    pub async fn run(&self) {
        let mut ticker = interval(INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut done = HashMap::new();
        loop {
            ticker.tick().await;
            if self.leader.load(Ordering::Relaxed)
                && let Err(e) = self.record(&mut done, Utc::now()).await
            {
                warn!(error = %format!("{e:#}"), "Cannot record the liquidity of the pools");
            }
        }
    }

    /// Records the pools that are not done in this hour.
    async fn record(
        &self,
        done: &mut HashMap<String, (i32, u32)>,
        now: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        use chrono::Datelike;
        let hour = (now.num_days_from_ce(), now.hour());

        let strategies = self.strategies.list().await?;
        let positions = self.monitor.get_positions().await;
        let pools: BTreeSet<String> = strategies
            .into_iter()
            .map(|s| s.settings.pool_address)
            .chain(positions.iter().map(|p| p.pool.to_string()))
            .collect();
        done.retain(|pool, _| pools.contains(pool));

        for pool in pools {
            if done.get(&pool) == Some(&hour) {
                continue;
            }
            // A wrong pool must not stop the others
            match self.pools.get_pool_state(&pool).await {
                Ok(state) => {
                    self.records.insert(&pool, now, state.liquidity).await?;
                    debug!(pool, liquidity = state.liquidity, "Liquidity recorded");
                    done.insert(pool, hour);
                }
                Err(e) => warn!(pool, error = %format!("{e:#}"), "Cannot read the pool"),
            }
        }
        Ok(())
    }
}
