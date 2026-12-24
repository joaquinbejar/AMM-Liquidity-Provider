//! Strategy executor for automated position management.

use super::{
    Decision, DecisionConfig, DecisionContext, DecisionEngine, FeeGrowth, PaybackCheck,
    RebalancePrices,
};
use crate::emergency::{CircuitBreaker, CircuitState};
use crate::monitor::{MonitoredPosition, PositionMonitor};
use crate::operations::{OperationRequest, OperationStatus, Operator};
use anyhow::{Context, bail};
use chrono::Utc;
use clmm_lp_protocols::prelude::*;
use solana_sdk::pubkey::Pubkey;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, watch};
use tokio::time::{MissedTickBehavior, interval};
use tracing::{debug, error, info, warn};
use uuid::Uuid;

/// Configuration for strategy execution.
#[derive(Debug, Clone)]
pub struct ExecutorConfig {
    /// Evaluation interval in seconds.
    pub eval_interval_secs: u64,
    /// Whether to execute decisions, or only log them.
    pub auto_execute: bool,
    /// Maximum slippage of each transaction, in basis points.
    pub slippage_bps: u16,
    /// A rebalance is only done if the fees pay its cost in this time.
    pub max_payback_hours: u32,
    /// Highest priority fee of a transaction, to estimate the cost.
    pub max_priority_fee_lamports: u64,
    /// Dry run mode - simulate but don't execute.
    pub dry_run: bool,
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            eval_interval_secs: 300, // 5 minutes
            auto_execute: false,
            slippage_bps: 50, // 0.5%
            max_payback_hours: 48,
            max_priority_fee_lamports: 1_000_000,
            dry_run: true,
        }
    }
}

/// Strategy executor for automated position management.
pub struct StrategyExecutor {
    /// Position monitor.
    monitor: Arc<PositionMonitor>,
    /// Decision engine.
    decision_engine: DecisionEngine,
    /// Executes the decisions.
    operator: Arc<Operator>,
    /// Opens when the evaluations fail.
    circuit_breaker: Arc<CircuitBreaker>,
    /// Open when the data of the monitor is old.
    monitor_breaker: Option<Arc<CircuitBreaker>>,
    /// Fees of each pool.
    growth: Mutex<HashMap<Pubkey, FeeGrowth>>,
    /// Configuration.
    config: ExecutorConfig,
    /// Pool whose positions are managed. Without it, all of them.
    pool: Option<Pubkey>,
    /// Set to stop the loop.
    stopped: watch::Sender<bool>,
    /// Pool reader for fetching state.
    pool_reader: WhirlpoolReader,
    /// Position reader for fetching amounts.
    position_reader: PositionReader,
}

impl StrategyExecutor {
    /// Creates a new strategy executor.
    #[must_use]
    pub fn new(
        provider: Arc<RpcProvider>,
        monitor: Arc<PositionMonitor>,
        operator: Arc<Operator>,
        config: ExecutorConfig,
    ) -> Self {
        Self {
            monitor,
            decision_engine: DecisionEngine::default(),
            operator,
            circuit_breaker: Arc::new(CircuitBreaker::default()),
            monitor_breaker: None,
            growth: Mutex::default(),
            config,
            pool: None,
            stopped: watch::Sender::new(false),
            pool_reader: WhirlpoolReader::new(provider.clone()),
            position_reader: PositionReader::new(provider),
        }
    }

    /// Manages only the positions of this pool.
    pub fn set_pool(&mut self, pool: Pubkey) {
        self.pool = Some(pool);
    }

    /// Sets the decision engine configuration.
    pub fn set_decision_config(&mut self, config: DecisionConfig) {
        self.decision_engine.set_config(config);
    }

    /// Takes no decisions while the breaker of the monitor is open.
    pub fn set_monitor_breaker(&mut self, breaker: Arc<CircuitBreaker>) {
        self.monitor_breaker = Some(breaker);
    }

    /// Gets the circuit breaker.
    pub fn circuit_breaker(&self) -> &Arc<CircuitBreaker> {
        &self.circuit_breaker
    }

    /// Runs the strategy execution loop until [`Self::stop`] is called.
    pub async fn start(&self) {
        let mut stopped = self.stopped.subscribe();

        // An interval of zero panics
        let mut ticker = interval(Duration::from_secs(self.config.eval_interval_secs.max(1)));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

        info!(
            interval_secs = self.config.eval_interval_secs,
            auto_execute = self.config.auto_execute,
            dry_run = self.config.dry_run,
            "Starting strategy executor"
        );

        loop {
            tokio::select! {
                biased;
                _ = stopped.wait_for(|stopped| *stopped) => break,
                _ = ticker.tick() => {}
            }

            // Check circuit breaker
            if !self.circuit_breaker.is_allowed().await {
                warn!("Circuit breaker open, skipping evaluation");
                continue;
            }

            if let Some(breaker) = &self.monitor_breaker
                && breaker.state().await == CircuitState::Open
            {
                warn!("The positions are not up to date, skipping evaluation");
                continue;
            }

            if let Err(e) = self.evaluate_all().await {
                error!(error = %e, "Strategy evaluation failed");
                self.circuit_breaker.record_failure().await;
            } else {
                self.circuit_breaker.record_success().await;
            }
        }

        info!("Strategy executor stopped");
    }

    /// Stops the loop for good. An action in progress is not interrupted.
    pub fn stop(&self) {
        self.stopped.send_replace(true);
    }

    /// Evaluates the monitored positions of the pool.
    async fn evaluate_all(&self) -> anyhow::Result<()> {
        let mut positions = self.monitor.get_positions().await;
        positions.retain(|p| self.pool.is_none_or(|pool| p.pool == pool));

        // What the monitor knows about these ones is about to change
        let running = self.operator.store().running().await?;
        let busy: HashSet<Pubkey> = running
            .iter()
            .filter_map(|operation| operation.request.position())
            .collect();
        positions.retain(|p| !busy.contains(&p.address));

        debug!(count = positions.len(), "Evaluating positions");

        // The fees are measured even while the pool has no positions
        let mut pools: HashSet<Pubkey> = positions.iter().map(|p| p.pool).collect();
        pools.extend(self.pool);
        let mut states = HashMap::new();
        let mut failed = 0usize;
        for pool in pools {
            match self.pool_reader.get_pool_state(&pool.to_string()).await {
                Ok(state) => {
                    let mut growth = self.growth.lock().await;
                    growth.entry(pool).or_default().record(&state, Utc::now());
                    states.insert(pool, state);
                }
                Err(e) => {
                    warn!(pool = %pool, error = %format!("{e:#}"), "Failed to read the pool, no decision taken");
                    failed += 1;
                }
            }
        }

        for position in positions {
            if *self.stopped.borrow() {
                break;
            }
            let Some(pool) = states.get(&position.pool) else {
                continue;
            };
            if let Err(e) = self.evaluate_position(&position, pool).await {
                warn!(
                    position = %position.address,
                    error = %format!("{e:#}"),
                    "Failed to evaluate position"
                );
                failed += 1;
            }
        }

        // Surface failures so the circuit breaker can count them
        if failed > 0 {
            bail!("{failed} evaluations failed");
        }

        Ok(())
    }

    /// Evaluates a single position.
    async fn evaluate_position(
        &self,
        position: &MonitoredPosition,
        pool: &WhirlpoolState,
    ) -> anyhow::Result<()> {
        let context = DecisionContext {
            position: position.clone(),
            pool: pool.clone(),
            hours_since_rebalance: self.hours_since_rebalance(position).await?,
        };
        let decision = self.decision_engine.decide(&context);
        let Some(request) = request(position.address, &decision) else {
            return Ok(());
        };

        if let OperationRequest::Rebalance {
            tick_lower,
            tick_upper,
            ..
        } = request
            && !self.pays_off(position, (tick_lower, tick_upper)).await?
        {
            return Ok(());
        }

        info!(
            position = %position.address,
            decision = %decision.description(),
            auto_execute = self.config.auto_execute,
            dry_run = self.config.dry_run,
            "Decision requires action"
        );
        if self.config.auto_execute {
            self.execute(position, &request, &decision).await?;
        }
        Ok(())
    }

    /// Hours since the range was set, as far as it is known.
    async fn hours_since_rebalance(&self, position: &MonitoredPosition) -> anyhow::Result<u64> {
        let since = self
            .operator
            .store()
            .rebalanced_at(&position.address)
            .await?
            .or(position.pnl.tracked_since);
        Ok(since.map_or(0, |since| {
            u64::try_from((Utc::now() - since).num_hours()).unwrap_or_default()
        }))
    }

    /// Checks that the fees of the new range pay the rebalance soon enough.
    async fn pays_off(
        &self,
        position: &MonitoredPosition,
        range: (i32, i32),
    ) -> anyhow::Result<bool> {
        let growth = self
            .growth
            .lock()
            .await
            .get(&position.pool)
            .and_then(FeeGrowth::per_hour);
        let Some(growth) = growth else {
            info!(
                position = %position.address,
                "Rebalance delayed: the fees of the pool must be measured for an hour first"
            );
            return Ok(false);
        };

        let snapshot = self.position_reader.get_snapshot(&position.address).await?;
        let mints = [
            snapshot.pool.token_mint_a,
            snapshot.pool.token_mint_b,
            NATIVE_MINT,
        ];
        let prices = self.operator.prices().usd_prices(&mints).await?;
        let price = |mint: &Pubkey| prices.get(mint).copied().context("Missing market price");
        let check = PaybackCheck::new(
            &snapshot,
            range,
            self.config.slippage_bps,
            self.config.max_priority_fee_lamports,
            RebalancePrices {
                token_a: price(&mints[0])?,
                token_b: price(&mints[1])?,
                sol: price(&mints[2])?,
            },
            growth,
        );

        let pays_off = check.hours() <= f64::from(self.config.max_payback_hours);
        info!(
            position = %position.address,
            cost_usd = check.cost_usd,
            fees_usd_per_hour = check.fees_usd_per_hour,
            pays_off,
            "Rebalance cost checked"
        );
        Ok(pays_off)
    }

    /// Executes a decision, or simulates it in dry run.
    async fn execute(
        &self,
        position: &MonitoredPosition,
        request: &OperationRequest,
        decision: &Decision,
    ) -> anyhow::Result<()> {
        let slippage = self.config.slippage_bps;
        if self.config.dry_run {
            let Some(owner) = position.on_chain.owner else {
                info!(position = %position.address, "Dry run: the owner is unknown");
                return Ok(());
            };
            let simulation = self.operator.check(&owner, request, slippage).await?;
            info!(
                position = %position.address,
                compute_units = simulation.compute_units,
                "Dry run: the first transaction would work"
            );
            return Ok(());
        }

        // The wallet can follow positions of others
        if position.on_chain.owner != self.operator.wallet() {
            debug!(position = %position.address, "The position is of another wallet");
            return Ok(());
        }
        let reason = format!("strategy: {}", decision.description());
        let operation = self
            .operator
            .submit(Uuid::new_v4(), request, slippage, reason)
            .await?;
        let operation = self.operator.run(operation.id).await?;
        self.monitor.wake();

        if operation.status == OperationStatus::Failed {
            bail!(
                "{} failed: {}",
                request.kind(),
                operation.error.unwrap_or_default()
            );
        }
        Ok(())
    }
}

/// Operation that applies a decision, if it needs one.
fn request(position: Pubkey, decision: &Decision) -> Option<OperationRequest> {
    match *decision {
        Decision::Hold => None,
        Decision::Rebalance {
            new_tick_lower,
            new_tick_upper,
        } => Some(OperationRequest::Rebalance {
            position,
            tick_lower: new_tick_lower,
            tick_upper: new_tick_upper,
            follow_price: true,
        }),
        Decision::Close => Some(OperationRequest::Close { position }),
        Decision::CollectFees => Some(OperationRequest::Collect { position }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::PriceSource;
    use crate::monitor::{MonitorConfig, PositionPnL};
    use crate::operations::{ExecutionGuard, MemoryOperationStore};
    use crate::transaction::{TransactionConfig, TransactionManager};
    use async_trait::async_trait;
    use rust_decimal::Decimal;

    struct Nothing;

    #[async_trait]
    impl PriceSource for Nothing {
        async fn usd_prices(&self, _: &[Pubkey]) -> anyhow::Result<HashMap<Pubkey, Decimal>> {
            Ok(HashMap::new())
        }
    }

    #[async_trait]
    impl ExecutionGuard for Nothing {
        async fn may_execute(&self) -> bool {
            false
        }
    }

    fn position() -> MonitoredPosition {
        let (address, pool) = (Pubkey::new_unique(), Pubkey::new_unique());
        MonitoredPosition {
            address,
            pool,
            on_chain: OnChainPosition {
                address,
                pool,
                mint: Pubkey::new_unique(),
                owner: None,
                tick_lower: -64,
                tick_upper: 64,
                liquidity: 1_000,
                fee_growth_inside_a: 0,
                fee_growth_inside_b: 0,
                fees_owed_a: 0,
                fees_owed_b: 0,
            },
            pnl: PositionPnL::default(),
            in_range: false,
            last_updated: chrono::Utc::now(),
        }
    }

    fn executor(dry_run: bool) -> StrategyExecutor {
        // Nothing listens on port 1, so every RPC call fails
        let provider = Arc::new(RpcProvider::new(RpcConfig {
            primary_url: "http://127.0.0.1:1".to_string(),
            fallback_urls: vec![],
            max_retries: 0,
            ..RpcConfig::default()
        }));
        let operator = Operator::new(
            provider.clone(),
            Arc::new(TransactionManager::new(
                provider.clone(),
                TransactionConfig::default(),
            )),
            Arc::new(Nothing),
            Arc::new(MemoryOperationStore::default()),
            Arc::new(Nothing),
        );
        StrategyExecutor::new(
            provider.clone(),
            Arc::new(PositionMonitor::new(provider, MonitorConfig::default())),
            Arc::new(operator),
            ExecutorConfig {
                auto_execute: true,
                dry_run,
                ..ExecutorConfig::default()
            },
        )
    }

    #[tokio::test]
    async fn failed_evaluations_reach_the_circuit_breaker() {
        let executor = executor(true);
        executor.monitor.insert_for_test(position()).await;

        assert!(executor.evaluate_all().await.is_err());
    }

    #[tokio::test]
    async fn positions_of_other_pools_are_ignored() {
        let mut executor = executor(true);
        executor.monitor.insert_for_test(position()).await;
        executor.set_pool(Pubkey::new_unique());

        // Only the pool of the strategy is read, and there is no RPC
        let error = executor.evaluate_all().await.unwrap_err();
        assert_eq!(error.to_string(), "1 evaluations failed");
    }

    #[tokio::test]
    async fn stopping_does_not_wait_for_the_next_evaluation() {
        let executor = Arc::new(executor(true));
        let running = tokio::spawn({
            let executor = executor.clone();
            async move { executor.start().await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!running.is_finished());

        executor.stop();

        tokio::time::timeout(Duration::from_secs(1), running)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn only_holding_needs_no_operation() {
        let position = Pubkey::new_unique();

        assert_eq!(request(position, &Decision::Hold), None);
        assert_eq!(
            request(position, &Decision::Close),
            Some(OperationRequest::Close { position })
        );
    }

    #[tokio::test]
    async fn a_position_without_history_waits_the_whole_interval() {
        let hours = executor(true).hours_since_rebalance(&position()).await;
        assert_eq!(hours.unwrap(), 0);
    }
}
