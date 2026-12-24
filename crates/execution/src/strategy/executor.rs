//! Strategy executor for automated position management.

use super::{
    Decision, DecisionConfig, DecisionContext, DecisionEngine, RebalanceConfig, RebalanceExecutor,
    RebalanceParams,
};
use crate::emergency::CircuitBreaker;
use crate::error::ExecutionError;
use crate::lifecycle::{LifecycleTracker, RebalanceReason};
use crate::monitor::PositionMonitor;
use crate::transaction::TransactionManager;
use crate::wallet::Wallet;
use anyhow::Context;
use clmm_lp_protocols::prelude::*;
use rust_decimal::Decimal;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::interval;
use tracing::{debug, error, info, warn};

/// Configuration for strategy execution.
#[derive(Debug, Clone)]
pub struct ExecutorConfig {
    /// Evaluation interval in seconds.
    pub eval_interval_secs: u64,
    /// Whether to execute decisions automatically.
    pub auto_execute: bool,
    /// Whether to require confirmation before executing.
    pub require_confirmation: bool,
    /// Maximum slippage tolerance (as percentage).
    pub max_slippage_pct: Decimal,
    /// Dry run mode - simulate but don't execute.
    pub dry_run: bool,
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            eval_interval_secs: 300, // 5 minutes
            auto_execute: false,     // Require manual confirmation by default
            require_confirmation: true,
            max_slippage_pct: Decimal::new(5, 3), // 0.5%
            dry_run: false,
        }
    }
}

/// Strategy executor for automated position management.
pub struct StrategyExecutor {
    /// Position monitor.
    monitor: Arc<PositionMonitor>,
    /// Decision engine.
    decision_engine: DecisionEngine,
    /// Transaction manager.
    #[allow(dead_code)]
    tx_manager: Arc<TransactionManager>,
    /// Rebalance executor.
    rebalance_executor: RebalanceExecutor,
    /// Circuit breaker.
    circuit_breaker: Arc<CircuitBreaker>,
    /// Lifecycle tracker.
    lifecycle: Arc<LifecycleTracker>,
    /// Wallet for signing.
    wallet: Option<Arc<Wallet>>,
    /// Configuration.
    config: ExecutorConfig,
    /// Running flag.
    running: std::sync::atomic::AtomicBool,
    /// Pool reader for fetching state.
    pool_reader: WhirlpoolReader,
}

impl StrategyExecutor {
    /// Creates a new strategy executor.
    pub fn new(
        provider: Arc<RpcProvider>,
        monitor: Arc<PositionMonitor>,
        tx_manager: Arc<TransactionManager>,
        config: ExecutorConfig,
    ) -> Self {
        let lifecycle = Arc::new(LifecycleTracker::new());
        let circuit_breaker = Arc::new(CircuitBreaker::default());
        let pool_reader = WhirlpoolReader::new(provider.clone());

        let mut rebalance_executor = RebalanceExecutor::new(
            provider,
            tx_manager.clone(),
            lifecycle.clone(),
            RebalanceConfig::default(),
        );
        rebalance_executor.set_dry_run(config.dry_run);

        Self {
            monitor,
            decision_engine: DecisionEngine::default(),
            tx_manager,
            rebalance_executor,
            circuit_breaker,
            lifecycle,
            wallet: None,
            config,
            running: std::sync::atomic::AtomicBool::new(false),
            pool_reader,
        }
    }

    /// Sets the wallet for signing transactions.
    pub fn set_wallet(&mut self, wallet: Arc<Wallet>) {
        self.wallet = Some(wallet.clone());
        self.rebalance_executor.set_wallet(wallet);
    }

    /// Sets the decision engine configuration.
    pub fn set_decision_config(&mut self, config: DecisionConfig) {
        self.decision_engine.set_config(config);
    }

    /// Enables or disables dry run mode.
    pub fn set_dry_run(&mut self, dry_run: bool) {
        self.config.dry_run = dry_run;
        self.rebalance_executor.set_dry_run(dry_run);
    }

    /// Gets the circuit breaker.
    pub fn circuit_breaker(&self) -> &Arc<CircuitBreaker> {
        &self.circuit_breaker
    }

    /// Gets the lifecycle tracker.
    pub fn lifecycle(&self) -> &Arc<LifecycleTracker> {
        &self.lifecycle
    }

    /// Starts the strategy execution loop.
    pub async fn start(&self) {
        self.running
            .store(true, std::sync::atomic::Ordering::SeqCst);

        let eval_interval = Duration::from_secs(self.config.eval_interval_secs);
        let mut ticker = interval(eval_interval);

        info!(
            interval_secs = self.config.eval_interval_secs,
            auto_execute = self.config.auto_execute,
            dry_run = self.config.dry_run,
            "Starting strategy executor"
        );

        while self.running.load(std::sync::atomic::Ordering::SeqCst) {
            ticker.tick().await;

            // Check circuit breaker
            if !self.circuit_breaker.is_allowed().await {
                warn!("Circuit breaker open, skipping evaluation");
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

    /// Stops the strategy execution loop.
    pub fn stop(&self) {
        self.running
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Evaluates all monitored positions.
    async fn evaluate_all(&self) -> anyhow::Result<()> {
        let positions = self.monitor.get_positions().await;

        debug!(count = positions.len(), "Evaluating positions");

        let total = positions.len();
        let mut failed = 0usize;

        for position in positions {
            if let Err(e) = self.evaluate_position(&position).await {
                warn!(
                    position = %position.address,
                    error = %e,
                    "Failed to evaluate position"
                );
                failed += 1;
            }
        }

        // Surface failures so the circuit breaker can count them
        if failed > 0 {
            anyhow::bail!("{failed} of {total} position evaluations failed");
        }

        Ok(())
    }

    /// Evaluates a single position.
    async fn evaluate_position(
        &self,
        position: &crate::monitor::MonitoredPosition,
    ) -> anyhow::Result<()> {
        // Fetch current pool state
        let pool = self
            .pool_reader
            .get_pool_state(&position.pool.to_string())
            .await
            .context("Failed to read pool state, no decision taken")?;

        // Calculate hours since last rebalance from lifecycle
        let hours_since_rebalance = self
            .calculate_hours_since_rebalance(&position.address)
            .await;

        let context = DecisionContext {
            position: position.clone(),
            pool: pool.clone(),
            hours_since_rebalance,
        };

        let decision = self.decision_engine.decide(&context);

        if decision.requires_transaction() {
            info!(
                position = %position.address,
                decision = %decision.description(),
                dry_run = self.config.dry_run,
                "Decision requires action"
            );

            if self.config.auto_execute {
                self.execute_decision(position, &decision, &pool).await?;
            }
        }

        Ok(())
    }

    /// Calculates hours since last rebalance.
    async fn calculate_hours_since_rebalance(&self, position: &solana_sdk::pubkey::Pubkey) -> u64 {
        let events = self.lifecycle.get_events(position).await;

        // Find the last rebalance event
        for event in events.iter().rev() {
            if event.event_type == crate::lifecycle::LifecycleEventType::Rebalanced {
                let duration = chrono::Utc::now() - event.timestamp;
                return duration.num_hours().max(0) as u64;
            }
        }

        // If no rebalance, use position open time
        if let Some(summary) = self.lifecycle.get_summary(position).await {
            let duration = chrono::Utc::now() - summary.opened_at;
            return duration.num_hours().max(0) as u64;
        }

        // Default to a large value to allow rebalancing
        u64::MAX
    }

    /// Executes a decision.
    async fn execute_decision(
        &self,
        position: &crate::monitor::MonitoredPosition,
        decision: &Decision,
        _pool: &WhirlpoolState,
    ) -> anyhow::Result<()> {
        info!(
            position = %position.address,
            decision = %decision.description(),
            "Executing decision"
        );

        match decision {
            Decision::Hold => {
                // Nothing to do
            }
            Decision::Rebalance {
                new_tick_lower,
                new_tick_upper,
            } => {
                let params = RebalanceParams {
                    position: position.address,
                    pool: position.pool,
                    current_tick_lower: position.on_chain.tick_lower,
                    current_tick_upper: position.on_chain.tick_upper,
                    new_tick_lower: *new_tick_lower,
                    new_tick_upper: *new_tick_upper,
                    current_liquidity: position.on_chain.liquidity,
                    reason: if !position.in_range {
                        RebalanceReason::RangeExit
                    } else {
                        RebalanceReason::ILThreshold
                    },
                    current_il_pct: position.pnl.il_pct,
                };

                let result = self.rebalance_executor.execute(params).await;

                if !result.success && !result.skipped {
                    anyhow::bail!(
                        "Rebalance failed: {}",
                        result.error.unwrap_or_else(|| "unknown error".to_string())
                    );
                }
            }
            Decision::Close => self.unimplemented_action("Position close")?,
            Decision::IncreaseLiquidity { .. } => {
                self.unimplemented_action("Liquidity increase")?;
            }
            Decision::DecreaseLiquidity { .. } => {
                self.unimplemented_action("Liquidity decrease")?;
            }
            Decision::CollectFees => self.unimplemented_action("Fee collection")?,
        }

        Ok(())
    }

    /// Reports an action without on-chain support: logged in dry run, an error otherwise.
    fn unimplemented_action(&self, action: &'static str) -> Result<(), ExecutionError> {
        if self.config.dry_run {
            info!(action, "Dry run mode: action not executed");
            return Ok(());
        }
        Err(ExecutionError::NotImplemented(action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::{MonitorConfig, MonitoredPosition, PositionPnL};
    use crate::transaction::TransactionConfig;
    use solana_sdk::pubkey::Pubkey;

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
        StrategyExecutor::new(
            provider.clone(),
            Arc::new(PositionMonitor::new(
                provider.clone(),
                MonitorConfig::default(),
            )),
            Arc::new(TransactionManager::new(
                provider,
                TransactionConfig::default(),
            )),
            ExecutorConfig {
                auto_execute: true,
                dry_run,
                ..ExecutorConfig::default()
            },
        )
    }

    #[tokio::test]
    async fn rpc_failure_stops_the_evaluation() {
        // Out of range and never rebalanced: a made-up pool would trigger a rebalance
        let err = executor(true)
            .evaluate_position(&position())
            .await
            .unwrap_err();

        assert!(err.to_string().contains("no decision taken"));
    }

    #[tokio::test]
    async fn failed_evaluations_reach_the_circuit_breaker() {
        let executor = executor(true);
        executor.monitor.insert_for_test(position()).await;

        assert!(executor.evaluate_all().await.is_err());
    }

    #[test]
    fn unimplemented_actions_only_pass_in_dry_run() {
        assert!(
            executor(true)
                .unimplemented_action("Position close")
                .is_ok()
        );
        assert!(
            executor(false)
                .unimplemented_action("Position close")
                .is_err()
        );
    }
}
