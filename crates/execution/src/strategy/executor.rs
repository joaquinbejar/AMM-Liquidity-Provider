//! Strategy executor for automated position management.

use super::{
    Decision, DecisionConfig, DecisionContext, DecisionEngine, DecisionRecord, FeeGrowth,
    MemoryJournal, Outcome, PaybackCheck, RebalancePrices, StrategyJournal, rewards_per_hour,
};
use crate::alerts::{Alert, AlertLevel, AlertType};
use crate::emergency::{CircuitBreaker, CircuitState};
use crate::monitor::{MonitoredPosition, PoolPnL, PositionMonitor};
use crate::operations::{OperationRequest, OperationStatus, Operator};
use anyhow::{Context, bail};
use chrono::Utc;
use clmm_lp_protocols::prelude::*;
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OnceCell, watch};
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
    /// Loss in USD since the strategy started that closes everything and stops it. It
    /// counts every position, also the ones already closed.
    pub max_loss_usd: Option<Decimal>,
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
            max_loss_usd: None,
        }
    }
}

/// Time between evaluations while everything is being closed.
const CLOSING_INTERVAL: Duration = Duration::from_secs(15);

/// What happened with a decision.
struct Effect {
    outcome: Outcome,
    detail: Option<String>,
    operation: Option<Uuid>,
    new_position: Option<Pubkey>,
}

impl Effect {
    fn new(outcome: Outcome, detail: Option<String>) -> Self {
        Self {
            outcome,
            detail,
            operation: None,
            new_position: None,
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
    /// Where the decisions are kept.
    journal: Arc<dyn StrategyJournal>,
    /// Last decision about each position.
    decisions: Mutex<HashMap<Pubkey, DecisionRecord>>,
    /// Why everything must be closed. Once set, a better price does not change it.
    halting: OnceCell<String>,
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
            journal: Arc::new(MemoryJournal::default()),
            decisions: Mutex::default(),
            halting: OnceCell::new(),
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

    /// Sets where the decisions are kept.
    pub fn set_journal(&mut self, journal: Arc<dyn StrategyJournal>) {
        self.journal = journal;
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

            let mut allowed = self.circuit_breaker.is_allowed().await;
            if !allowed {
                warn!("Circuit breaker open, only checking the maximum loss");
            }
            if let Some(breaker) = &self.monitor_breaker
                && breaker.state().await == CircuitState::Open
            {
                warn!("The positions are not up to date, only checking the maximum loss");
                allowed = false;
            }

            if let Err(e) = self.evaluate_all(allowed).await {
                error!(error = %e, "Strategy evaluation failed");
                if allowed {
                    self.circuit_breaker.record_failure().await;
                }
            } else if allowed {
                self.circuit_breaker.record_success().await;
            }
            if self.halting.initialized() {
                ticker.reset_after(CLOSING_INTERVAL);
            }
        }

        info!("Strategy executor stopped");
    }

    /// Stops the loop for good. An action in progress is not interrupted.
    pub fn stop(&self) {
        self.stopped.send_replace(true);
    }

    /// Evaluates the monitored positions of the pool. If it is not `allowed`, because of
    /// a circuit breaker, only the maximum loss can close them.
    async fn evaluate_all(&self, allowed: bool) -> anyhow::Result<()> {
        let max_loss = self.check_max_loss().await?;
        if !allowed && max_loss.is_none() {
            return Ok(());
        }
        let mut positions = self.monitor.get_positions().await;
        positions.retain(|p| self.pool.is_none_or(|pool| p.pool == pool));

        // What the monitor knows about these ones is about to change
        let running = self.operator.store().running().await?;
        if self.halting.initialized() {
            for operation in running.iter().filter(|o| Some(o.pool) == self.pool) {
                let slippage = self.operator.limits().max_slippage_bps;
                self.operator.close_instead(operation.id, slippage).await?;
            }
        }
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
                return Ok(());
            }
            let Some(pool) = states.get(&position.pool) else {
                continue;
            };
            let max_loss = max_loss.as_deref();
            if let Err(e) = self.evaluate_position(&position, pool, max_loss).await {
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
        if self.halting.initialized() {
            self.finish_halt().await?;
        }
        Ok(())
    }

    /// Checks the maximum loss. Returns why everything must be closed, if it must.
    async fn check_max_loss(&self) -> anyhow::Result<Option<String>> {
        if let Some(reason) = self.halting.get() {
            return Ok(Some(reason.clone()));
        }
        let Some(pool) = self.pool else {
            return Ok(None);
        };
        let positions = self.monitor.pool_positions(&pool).await?;
        let costs = self.operator.store().totals(&pool).await?;
        let pnl = PoolPnL::new(&positions, &costs, self.owner(), Utc::now());
        if !pnl.fresh {
            if self.config.max_loss_usd.is_some() {
                warn!(pool = %pool, "The values are not recent: the maximum loss is not checked");
            }
            return Ok(None);
        }

        let net = pnl.net_usd();
        let loss = self.journal.starting_pnl(net).await? - net;
        let Some(max) = self.config.max_loss_usd.filter(|max| loss >= *max) else {
            return Ok(None);
        };
        let reason = format!(
            "The strategy lost {loss:.2} USD since it started, and the maximum is {}",
            max.normalize()
        );
        if self.executes() {
            error!(pool = %pool, reason, "Closing every position of the strategy");
            let message = format!("{reason}. Closing its positions and stopping it");
            self.alert(message).await;
            let _ = self.halting.set(reason.clone());
        }
        Ok(Some(reason))
    }

    /// Stops the strategy once nothing is open.
    async fn finish_halt(&self) -> anyhow::Result<()> {
        let running = self.operator.store().running().await?;
        if running.iter().any(|o| Some(o.pool) == self.pool) {
            return Ok(());
        }
        // The monitor can still list what was just closed, or not list what was opened
        self.monitor.update_all().await?;
        let mut positions = self.monitor.get_positions().await;
        positions.retain(|p| Some(p.pool) == self.pool && p.on_chain.owner == self.owner());
        if positions.is_empty() {
            self.journal.halt().await?;
            self.stop();
            self.alert("The strategy closed its positions and stopped".to_string())
                .await;
        }
        Ok(())
    }

    async fn alert(&self, message: String) {
        let kind = AlertType::Custom("Maximum loss".to_string());
        let mut alert = Alert::new(AlertLevel::Critical, kind, message);
        if let Some(pool) = &self.pool {
            alert = alert.with_pool(pool);
        }
        self.monitor.notify(alert).await;
    }

    /// Whether the decisions are executed for real.
    fn executes(&self) -> bool {
        self.config.auto_execute && !self.config.dry_run
    }

    /// Wallet whose positions count. A dry run includes the ones of others.
    fn owner(&self) -> Option<Pubkey> {
        self.operator.wallet().filter(|_| !self.config.dry_run)
    }

    /// Evaluates a single position.
    async fn evaluate_position(
        &self,
        position: &MonitoredPosition,
        pool: &WhirlpoolState,
        max_loss: Option<&str>,
    ) -> anyhow::Result<()> {
        let context = DecisionContext {
            position: position.clone(),
            pool: pool.clone(),
            hours_since_rebalance: self.hours_since_rebalance(position).await?,
        };
        let (mut decision, mut reason) = match max_loss {
            Some(reason) => (Decision::Close, reason.to_string()),
            None => self.decision_engine.decide(&context),
        };

        let mut detail = None;
        if let Decision::Rebalance {
            new_tick_lower,
            new_tick_upper,
        } = decision
        {
            let range = (new_tick_lower, new_tick_upper);
            let (pays_off, explanation) = match self.pays_off(position, range).await {
                Ok(check) => check,
                Err(e) => {
                    let effect = Effect::new(Outcome::Failed, Some(format!("{e:#}")));
                    self.record(position, &decision, reason, effect).await;
                    return Err(e);
                }
            };
            if !pays_off {
                let effect = Effect::new(Outcome::Delayed, Some(explanation));
                let Some(collect) = self.decision_engine.must_collect(position) else {
                    self.record(position, &decision, reason, effect).await;
                    return Ok(());
                };
                (decision, reason) = (Decision::CollectFees, collect);
            } else {
                detail = Some(explanation);
            }
        }

        let Some(request) = request(position.address, &decision) else {
            let effect = Effect::new(Outcome::Held, None);
            self.record(position, &decision, reason, effect).await;
            return Ok(());
        };
        info!(
            position = %position.address,
            decision = %decision.description(),
            reason,
            auto_execute = self.config.auto_execute,
            dry_run = self.config.dry_run,
            "Decision requires action"
        );
        let result = if self.config.auto_execute {
            self.execute(position, &request, &decision, &reason).await
        } else {
            Ok(Effect::new(Outcome::Logged, None))
        };
        let (mut effect, result) = match result {
            Ok(effect) => (effect, Ok(())),
            Err(e) => (Effect::new(Outcome::Failed, Some(format!("{e:#}"))), Err(e)),
        };
        effect.detail = effect.detail.or(detail);
        // Only a finished change is a failure of the evaluation if it failed
        let failed = effect.outcome == Outcome::Failed && result.is_ok();
        let error = effect.detail.clone().unwrap_or_default();
        self.record(position, &decision, reason, effect).await;
        if failed {
            bail!("{} failed: {error}", request.kind());
        }
        result
    }

    /// Keeps a decision. The same one again only changes the record.
    async fn record(
        &self,
        position: &MonitoredPosition,
        decision: &Decision,
        reason: String,
        effect: Effect,
    ) {
        let now = Utc::now();
        let mut decisions = self.decisions.lock().await;
        let last = decisions.get(&position.address).filter(|last| {
            last.action == decision.action()
                && last.outcome == effect.outcome
                && last.operation.is_none()
                && effect.operation.is_none()
        });
        let record = DecisionRecord {
            id: last.map_or_else(Uuid::new_v4, |last| last.id),
            position: position.address,
            action: decision.action().to_string(),
            reason,
            outcome: effect.outcome,
            detail: effect.detail,
            operation: effect.operation,
            new_position: effect.new_position,
            first_at: last.map_or(now, |last| last.first_at),
            last_at: now,
            times: last.map_or(1, |last| last.times.saturating_add(1)),
        };
        // Losing a record must not stop the strategy
        if let Err(e) = self.journal.record(&record).await {
            warn!(position = %position.address, error = %format!("{e:#}"), "Cannot save the decision");
        }
        decisions.insert(position.address, record);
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

    /// Checks that the income of the new range pays the rebalance soon enough, and
    /// explains it.
    async fn pays_off(
        &self,
        position: &MonitoredPosition,
        range: (i32, i32),
    ) -> anyhow::Result<(bool, String)> {
        let growth = self
            .growth
            .lock()
            .await
            .get(&position.pool)
            .and_then(FeeGrowth::per_hour);
        let Some(growth) = growth else {
            let reason = "The fees of the pool must be measured for an hour first";
            return Ok((false, reason.to_string()));
        };

        let snapshot = self.position_reader.get_snapshot(&position.address).await?;
        let (mint_a, mint_b) = (snapshot.pool.token_mint_a, snapshot.pool.token_mint_b);
        let mut mints = vec![mint_a, mint_b, NATIVE_MINT];
        mints.extend(snapshot.rewards.iter().map(|r| r.mint));
        let prices = self.operator.prices().usd_prices(&mints).await?;
        let price = |mint: &Pubkey| prices.get(mint).copied().context("Missing market price");
        let decimals = snapshot.rewards.iter().map(|r| (r.mint, r.decimals));
        let check = PaybackCheck::new(
            &snapshot,
            range,
            self.config.slippage_bps,
            self.config.max_priority_fee_lamports,
            RebalancePrices {
                token_a: price(&mint_a)?,
                token_b: price(&mint_b)?,
                sol: price(&NATIVE_MINT)?,
            },
            growth,
            rewards_per_hour(&snapshot.pool, &prices, &decimals.collect()),
        );

        let max = self.config.max_payback_hours;
        let pays_off = check.hours() <= f64::from(max);
        let time = if check.hours().is_finite() {
            format!("pay it in {:.1} hours", check.hours())
        } else {
            "never pay it".to_string()
        };
        let explanation = format!(
            "It costs up to {:.2} USD. Fees and rewards of {:.4} USD per hour would {time}, \
             and the maximum is {max} hours",
            check.cost_usd, check.income_usd_per_hour
        );
        info!(position = %position.address, pays_off, explanation, "Rebalance cost checked");
        Ok((pays_off, explanation))
    }

    /// Executes a decision, or simulates it in dry run.
    async fn execute(
        &self,
        position: &MonitoredPosition,
        request: &OperationRequest,
        decision: &Decision,
        reason: &str,
    ) -> anyhow::Result<Effect> {
        // The most important thing about a maximum loss is to get out
        let slippage = if self.halting.initialized() {
            self.operator.limits().max_slippage_bps
        } else {
            self.config.slippage_bps
        };
        if self.config.dry_run {
            let Some(owner) = position.on_chain.owner else {
                let detail = "The owner of the position is unknown".to_string();
                return Ok(Effect::new(Outcome::Ignored, Some(detail)));
            };
            let simulation = self.operator.check(&owner, request, slippage).await?;
            info!(
                position = %position.address,
                compute_units = simulation.compute_units,
                "Dry run: the first transaction would work"
            );
            return Ok(Effect::new(Outcome::Simulated, None));
        }

        // The wallet can follow positions of others
        if position.on_chain.owner != self.operator.wallet() {
            debug!(position = %position.address, "The position is of another wallet");
            let detail = "The position is of another wallet".to_string();
            return Ok(Effect::new(Outcome::Ignored, Some(detail)));
        }
        let reason = format!("strategy: {}. {reason}", decision.description());
        let operation = self
            .operator
            .submit(Uuid::new_v4(), request, slippage, reason)
            .await?;
        let operation = self.operator.run(operation.id).await?;
        self.monitor.wake();

        Ok(Effect {
            outcome: match operation.status {
                OperationStatus::Done => Outcome::Done,
                OperationStatus::Running => Outcome::Started,
                OperationStatus::Failed => Outcome::Failed,
            },
            detail: operation.error,
            operation: Some(operation.id),
            new_position: operation.new_position,
        })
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

        assert!(executor.evaluate_all(true).await.is_err());
    }

    #[tokio::test]
    async fn positions_of_other_pools_are_ignored() {
        let mut executor = executor(true);
        executor.monitor.insert_for_test(position()).await;
        executor.set_pool(Pubkey::new_unique());

        // Only the pool of the strategy is read, and there is no RPC
        let error = executor.evaluate_all(true).await.unwrap_err();
        assert_eq!(error.to_string(), "1 evaluations failed");
    }

    #[tokio::test]
    async fn a_circuit_breaker_does_not_stop_the_maximum_loss() {
        let mut executor = executor(true);
        executor.config.max_loss_usd = Some(50.into());
        let mut position = position();
        executor.set_pool(position.pool);
        set_pnl(&executor, &mut position, 0).await;

        // There is no RPC, so trying to do something fails
        executor.evaluate_all(false).await.unwrap();
        set_pnl(&executor, &mut position, -60).await;
        assert!(executor.evaluate_all(false).await.is_err());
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

    /// Keeps everything.
    #[derive(Default)]
    struct TestJournal {
        start: MemoryJournal,
        records: std::sync::Mutex<Vec<DecisionRecord>>,
    }

    #[async_trait]
    impl StrategyJournal for TestJournal {
        async fn record(&self, decision: &DecisionRecord) -> anyhow::Result<()> {
            self.records.lock().unwrap().push(decision.clone());
            Ok(())
        }
        async fn starting_pnl(&self, current: Decimal) -> anyhow::Result<Decimal> {
            self.start.starting_pnl(current).await
        }
        async fn halt(&self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    async fn set_pnl(executor: &StrategyExecutor, position: &mut MonitoredPosition, usd: i64) {
        position.pnl.net_pnl_usd = usd.into();
        position.pnl.valued_at = Some(Utc::now());
        executor.monitor.insert_for_test(position.clone()).await;
    }

    #[tokio::test]
    async fn the_maximum_loss_counts_since_the_start_and_does_not_go_back() {
        for dry_run in [true, false] {
            let mut executor = executor(dry_run);
            executor.config.max_loss_usd = Some(50.into());
            let mut position = position();
            executor.set_pool(position.pool);

            // It was already losing when the strategy started
            for (pnl, expected) in [(-30, false), (-79, false), (-80, true), (-70, !dry_run)] {
                set_pnl(&executor, &mut position, pnl).await;
                let reason = executor.check_max_loss().await.unwrap();
                assert_eq!(reason.is_some(), expected, "{pnl} {reason:?}");
            }
            assert_eq!(executor.halting.initialized(), !dry_run);
        }
    }

    #[tokio::test]
    async fn old_values_do_not_reach_the_maximum_loss() {
        let mut executor = executor(true);
        executor.config.max_loss_usd = Some(50.into());
        let mut position = position();
        executor.set_pool(position.pool);

        // Before the first update of the monitor nothing is known
        assert_eq!(executor.check_max_loss().await.unwrap(), None);
        set_pnl(&executor, &mut position, 0).await;
        assert_eq!(executor.check_max_loss().await.unwrap(), None);

        position.pnl.net_pnl_usd = (-90).into();
        position.pnl.valued_at = Some(Utc::now() - chrono::TimeDelta::hours(1));
        executor.monitor.insert_for_test(position).await;
        assert_eq!(executor.check_max_loss().await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_repeated_decision_is_the_same_record() {
        let mut executor = executor(true);
        let journal = Arc::new(TestJournal::default());
        executor.set_journal(journal.clone());
        let position = position();

        for outcome in [Outcome::Held, Outcome::Held, Outcome::Delayed] {
            let effect = Effect::new(outcome, None);
            executor
                .record(&position, &Decision::Hold, "why".to_string(), effect)
                .await;
        }

        let records = journal.records.lock().unwrap();
        assert_eq!(records[0].id, records[1].id);
        assert_ne!(records[1].id, records[2].id);
        assert_eq!(
            records.iter().map(|r| r.times).collect::<Vec<_>>(),
            [1, 2, 1]
        );
    }

    #[tokio::test]
    async fn a_position_without_history_waits_the_whole_interval() {
        let hours = executor(true).hours_since_rebalance(&position()).await;
        assert_eq!(hours.unwrap(), 0);
    }
}
