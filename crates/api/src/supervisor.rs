//! Runs the strategies that must be running.
//!
//! Requests only change the store. This is the only place that starts and stops
//! executors, and only in the replica that holds the leader lock.

use crate::state::{AlertUpdate, ExecutionConfig};
use crate::store::{DecisionStore, Journal, Strategy, StrategyStore, pnl_scope};
use anyhow::Context;
use chrono::{DateTime, Utc};
use clmm_lp_execution::prelude::{CircuitBreaker, Operator, PositionMonitor, StrategyExecutor};
use clmm_lp_protocols::prelude::RpcProvider;
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, broadcast};
use tokio::task::JoinHandle;
use tokio::time::{MissedTickBehavior, interval, timeout};
use tracing::{error, info, warn};
use uuid::Uuid;

/// Time between checks of the store and the lock.
const SYNC_INTERVAL: Duration = Duration::from_secs(5);

/// Time that the database has to list the strategies.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// Time given to the actions in progress when the server stops.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(25);

struct Running {
    /// Last change of the strategy when it was started.
    version: DateTime<Utc>,
    executor: Arc<StrategyExecutor>,
    task: JoinHandle<()>,
    stopping: bool,
}

/// Starts and stops the executors.
pub struct Supervisor {
    store: Arc<StrategyStore>,
    decisions: Arc<DecisionStore>,
    provider: Arc<RpcProvider>,
    monitor: Arc<PositionMonitor>,
    operator: Arc<Operator>,
    breaker: Arc<CircuitBreaker>,
    alerts: broadcast::Sender<AlertUpdate>,
    /// Whether every strategy only simulates its actions.
    dry_run: bool,
    execution: ExecutionConfig,
    /// Whether this replica is the one that executes.
    leader: Arc<AtomicBool>,
    executors: Mutex<HashMap<Uuid, Running>>,
    /// Continues the operations that are not finished.
    operations: Mutex<Option<JoinHandle<()>>>,
    wake: Arc<Notify>,
}

impl Supervisor {
    /// Creates a supervisor. Nothing runs until [`Self::run`].
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<StrategyStore>,
        decisions: Arc<DecisionStore>,
        provider: Arc<RpcProvider>,
        monitor: Arc<PositionMonitor>,
        operator: Arc<Operator>,
        breaker: Arc<CircuitBreaker>,
        alerts: broadcast::Sender<AlertUpdate>,
        dry_run: bool,
        execution: ExecutionConfig,
        leader: Arc<AtomicBool>,
    ) -> Self {
        Self {
            store,
            decisions,
            provider,
            monitor,
            operator,
            breaker,
            alerts,
            dry_run,
            execution,
            leader,
            executors: Mutex::default(),
            operations: Mutex::default(),
            wake: Arc::default(),
        }
    }

    /// Whether this replica is the one that executes strategies.
    #[must_use]
    pub fn is_leader(&self) -> bool {
        self.leader.load(Ordering::Relaxed)
    }

    /// Applies the changes of the store now, instead of in the next check.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Number of executors running in this replica.
    pub async fn running(&self) -> usize {
        self.executors.lock().await.len()
    }

    /// Keeps the executors as the store says. It never returns.
    pub async fn run(&self) {
        let mut ticker = interval(SYNC_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                () = self.wake.notified() => {}
            }
            self.sync().await;
        }
    }

    /// Starts and stops what is needed.
    pub async fn sync(&self) {
        let leader = self.store.lead().await;
        if self.leader.swap(leader, Ordering::Relaxed) != leader {
            info!(leader, "This replica changed its role");
        }
        if leader && !self.dry_run {
            self.resume_operations().await;
        }

        let wanted: HashMap<Uuid, Strategy> = if leader {
            // If it does not answer, the next check of the lock stops everything
            match timeout(LIST_TIMEOUT, self.store.list()).await {
                Ok(Ok(strategies)) => strategies
                    .into_iter()
                    .filter(|s| s.running)
                    .map(|s| (s.id, s))
                    .collect(),
                Ok(Err(e)) => {
                    warn!(error = %e, "Cannot read the strategies, nothing changes");
                    return;
                }
                Err(_) => {
                    warn!("The database does not answer, nothing changes");
                    return;
                }
            }
        } else {
            HashMap::new()
        };

        let mut executors = self.executors.lock().await;
        for (id, running) in executors.iter_mut() {
            let current = wanted.get(id).map(|s| s.updated_at);
            if !running.stopping && current != Some(running.version) {
                running.executor.stop();
                running.stopping = true;
            }
        }
        // An executor that is still finishing an action is not replaced yet
        executors.retain(|id, running| {
            let finished = running.task.is_finished();
            if finished && !running.stopping {
                error!(strategy = %id, "The executor ended unexpectedly");
            }
            !finished
        });
        for (id, strategy) in wanted {
            if let Entry::Vacant(entry) = executors.entry(id) {
                match self.start(&strategy) {
                    Ok(running) => {
                        entry.insert(running);
                    }
                    Err(e) => error!(strategy = %id, error = %e, "Cannot start the strategy"),
                }
            }
        }
    }

    async fn resume_operations(&self) {
        let mut task = self.operations.lock().await;
        if task.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let operator = self.operator.clone();
        *task = Some(tokio::spawn(async move {
            if let Err(e) = operator.resume().await {
                warn!(error = %format!("{e:#}"), "Cannot read the operations");
            }
        }));
    }

    fn start(&self, strategy: &Strategy) -> anyhow::Result<Running> {
        let settings = &strategy.settings;
        let pool: Pubkey = settings.pool_address.parse().context("Invalid pool")?;

        let config = settings.executor_config(self.dry_run, &self.execution);
        let owner = self.operator.wallet().filter(|_| !config.dry_run);
        let mut executor = StrategyExecutor::new(
            self.provider.clone(),
            self.monitor.clone(),
            self.operator.clone(),
            config,
        );
        executor.set_pool(pool);
        executor.set_monitor_breaker(self.breaker.clone());
        executor.set_decision_config(settings.decision_config());
        executor.set_journal(Arc::new(Journal {
            strategies: self.store.clone(),
            decisions: self.decisions.clone(),
            id: strategy.id,
            version: strategy.updated_at,
            scope: pnl_scope(owner),
        }));
        let executor = Arc::new(executor);

        let task = tokio::spawn({
            let (executor, wake) = (executor.clone(), self.wake.clone());
            let (alerts, name) = (self.alerts.clone(), settings.name.clone());
            async move {
                let _ = alerts.send(AlertUpdate::info(format!("Strategy {name} started")));
                executor.start().await;
                let _ = alerts.send(AlertUpdate::info(format!("Strategy {name} stopped")));
                wake.notify_one();
            }
        });
        info!(strategy = %strategy.id, pool = %pool, "Strategy started");

        Ok(Running {
            version: strategy.updated_at,
            executor,
            task,
            stopping: false,
        })
    }

    /// Stops every executor, waits for their actions and gives up the lead.
    /// The strategies stay as running in the store, for the next leader.
    pub async fn shutdown(&self) {
        // What is not finished continues in the next leader
        self.operator.stop();
        let operations = self.operations.lock().await.take();
        let executors: Vec<_> = self.executors.lock().await.drain().collect();
        for (_, running) in &executors {
            running.executor.stop();
        }
        let finished = timeout(SHUTDOWN_TIMEOUT, async {
            for (_, running) in executors {
                let _ = running.task.await;
            }
            if let Some(operations) = operations {
                let _ = operations.await;
            }
        });
        if finished.await.is_err() {
            warn!("Some actions did not stop in time");
        }
        self.leader.store(false, Ordering::Relaxed);
        self.store.step_down().await;
    }
}
