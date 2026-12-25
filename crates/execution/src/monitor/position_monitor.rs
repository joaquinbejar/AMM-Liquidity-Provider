//! Position monitor for real-time tracking.

use super::{PnLBaseline, PnLTracker, PositionPnL, RealizedPnL};
use crate::alerts::{Alert, MultiNotifier, Notifier, RuleContext, RulesEngine};
use crate::emergency::CircuitBreaker;
use crate::sync::{AccountListener, AccountUpdate};
use anyhow::Context;
use async_trait::async_trait;
use clmm_lp_protocols::prelude::*;
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, RwLock, mpsc, watch};
use tokio::time::{MissedTickBehavior, interval, sleep};
use tracing::{debug, error, info, warn};

/// Configuration for position monitoring.
#[derive(Debug, Clone)]
pub struct MonitorConfig {
    /// Polling interval in seconds.
    pub poll_interval_secs: u64,
    /// Whether to enable alerts.
    pub alerts_enabled: bool,
    /// IL threshold for warning alerts, as a fraction (0.05 is 5%).
    pub il_warning_threshold: Option<Decimal>,
    /// IL threshold for critical alerts, as a fraction.
    pub il_critical_threshold: Option<Decimal>,
    /// Range exit alert enabled.
    pub range_exit_alert: bool,
    /// Alert when the pending fees of a position exceed this value in USD.
    pub pending_fees_alert_usd: Option<Decimal>,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            poll_interval_secs: 30,
            alerts_enabled: true,
            il_warning_threshold: Some(Decimal::new(5, 2)), // 5%
            il_critical_threshold: Some(Decimal::new(10, 2)), // 10%
            range_exit_alert: true,
            pending_fees_alert_usd: None,
        }
    }
}

/// Source of token prices.
#[async_trait]
pub trait PriceSource: Send + Sync {
    /// Gets the USD price of each mint. Mints without a price are missing.
    async fn usd_prices(&self, mints: &[Pubkey]) -> anyhow::Result<HashMap<Pubkey, Decimal>>;
}

/// Keeps the PnL between restarts, and shares it between replicas: where the one of
/// each position starts, and the results of the ones that are over.
#[async_trait]
pub trait BaselineStore: Send + Sync {
    /// Loads every baseline.
    async fn load(&self) -> anyhow::Result<HashMap<Pubkey, PnLBaseline>>;
    /// Saves the baseline of a position.
    async fn save(&self, position: &Pubkey, baseline: &PnLBaseline) -> anyhow::Result<()>;
    /// Forgets the baseline of a position.
    async fn remove(&self, position: &Pubkey) -> anyhow::Result<()>;
    /// Adds a result. The same one, by position and start, is only added once.
    async fn record(&self, result: &RealizedPnL) -> anyhow::Result<()>;
    /// Returns the results of a pool, newest first.
    async fn realized(&self, pool: &Pubkey) -> anyhow::Result<Vec<RealizedPnL>>;
}

/// PnL in memory: a restart forgets it.
#[derive(Default)]
pub struct MemoryBaselineStore {
    baselines: RwLock<HashMap<Pubkey, PnLBaseline>>,
    results: RwLock<Vec<RealizedPnL>>,
}

#[async_trait]
impl BaselineStore for MemoryBaselineStore {
    async fn load(&self) -> anyhow::Result<HashMap<Pubkey, PnLBaseline>> {
        Ok(self.baselines.read().await.clone())
    }

    async fn save(&self, position: &Pubkey, baseline: &PnLBaseline) -> anyhow::Result<()> {
        let mut baselines = self.baselines.write().await;
        baselines.insert(*position, baseline.clone());
        Ok(())
    }

    async fn remove(&self, position: &Pubkey) -> anyhow::Result<()> {
        self.baselines.write().await.remove(position);
        Ok(())
    }

    async fn record(&self, result: &RealizedPnL) -> anyhow::Result<()> {
        let mut results = self.results.write().await;
        let key = |r: &RealizedPnL| (r.position, r.since);
        if !results.iter().any(|r| key(r) == key(result)) {
            results.push(result.clone());
        }
        Ok(())
    }

    async fn realized(&self, pool: &Pubkey) -> anyhow::Result<Vec<RealizedPnL>> {
        let results = self.results.read().await;
        let mut results: Vec<_> = results
            .iter()
            .filter(|r| r.pool == *pool)
            .cloned()
            .collect();
        results.sort_by_key(|r| std::cmp::Reverse(r.until));
        Ok(results)
    }
}

/// Positions of a pool, open and over, at the same moment.
#[derive(Debug, Clone, Default)]
pub struct PoolPositions {
    /// Open positions.
    pub open: Vec<MonitoredPosition>,
    /// Results of the ones that are over, newest first.
    pub realized: Vec<RealizedPnL>,
    /// Last time that everything was up to date.
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Something that happened to a monitored position.
#[derive(Debug, Clone)]
pub enum MonitorEvent {
    /// The position was read again.
    Updated(Box<MonitoredPosition>),
    /// The position is no longer in the wallet.
    Removed(Pubkey),
    /// An alert was triggered.
    Alert(Box<Alert>),
}

/// Monitored position state.
#[derive(Debug, Clone)]
pub struct MonitoredPosition {
    /// Position address.
    pub address: Pubkey,
    /// Pool address.
    pub pool: Pubkey,
    /// Current on-chain state.
    pub on_chain: OnChainPosition,
    /// USD value and PnL.
    pub pnl: PositionPnL,
    /// Whether position is currently in range.
    pub in_range: bool,
    /// Last update timestamp.
    pub last_updated: chrono::DateTime<chrono::Utc>,
}

type EventCallback = Box<dyn Fn(MonitorEvent) + Send + Sync>;

/// Position monitor for tracking multiple positions.
pub struct PositionMonitor {
    /// Position reader.
    position_reader: PositionReader,
    /// Monitored positions.
    positions: RwLock<HashMap<Pubkey, MonitoredPosition>>,
    /// Wallets whose positions are discovered.
    wallets: Vec<Pubkey>,
    /// Price source. Without it, positions have no USD value.
    prices: Option<Arc<dyn PriceSource>>,
    /// PnL baselines.
    pnl_tracker: Mutex<PnLTracker>,
    /// Where the PnL is kept.
    baselines: Arc<dyn BaselineStore>,
    /// Last update without errors.
    updated_at: RwLock<Option<chrono::DateTime<chrono::Utc>>>,
    /// Whether this process saves baselines and sends alerts. Only one replica
    /// must do it, but all of them can show positions.
    leader: Arc<AtomicBool>,
    /// Alert rules.
    rules: Mutex<RulesEngine>,
    /// Alert channels.
    notifiers: MultiNotifier,
    /// Event callback.
    on_event: Option<EventCallback>,
    /// Accounts of the positions and their pools.
    accounts: watch::Sender<BTreeSet<Pubkey>>,
    /// Brings forward the next update.
    wake: Notify,
    /// Configuration.
    config: MonitorConfig,
    /// Two updates at once could apply an old snapshot after a new one.
    updating: Mutex<()>,
}

impl PositionMonitor {
    /// Creates a new position monitor.
    pub fn new(provider: Arc<RpcProvider>, config: MonitorConfig) -> Self {
        Self {
            position_reader: PositionReader::new(provider),
            positions: RwLock::new(HashMap::new()),
            wallets: Vec::new(),
            prices: None,
            pnl_tracker: Mutex::new(PnLTracker::new()),
            baselines: Arc::new(MemoryBaselineStore::default()),
            updated_at: RwLock::default(),
            updating: Mutex::default(),
            leader: Arc::new(AtomicBool::new(true)),
            rules: Mutex::new(RulesEngine::from_config(&config)),
            notifiers: MultiNotifier::new(),
            on_event: None,
            accounts: watch::Sender::default(),
            wake: Notify::new(),
            config,
        }
    }

    /// Follows every position of these wallets.
    #[must_use]
    pub fn with_wallets(mut self, wallets: Vec<Pubkey>) -> Self {
        self.wallets = wallets;
        self
    }

    /// Sets the price source.
    #[must_use]
    pub fn with_prices(mut self, prices: Arc<dyn PriceSource>) -> Self {
        self.prices = Some(prices);
        self
    }

    /// Keeps the PnL baselines in a store.
    #[must_use]
    pub fn with_baselines(mut self, store: Arc<dyn BaselineStore>) -> Self {
        self.baselines = store;
        self
    }

    /// Saves baselines and sends alerts only while the flag is set.
    #[must_use]
    pub fn with_leader_flag(mut self, leader: Arc<AtomicBool>) -> Self {
        self.leader = leader;
        self
    }

    /// Adds an alert channel.
    #[must_use]
    pub fn with_notifier<N: Notifier + 'static>(mut self, notifier: N) -> Self {
        self.notifiers.add(notifier);
        self
    }

    /// Sets the event callback.
    #[must_use]
    pub fn with_event_callback<F>(mut self, callback: F) -> Self
    where
        F: Fn(MonitorEvent) + Send + Sync + 'static,
    {
        self.on_event = Some(Box::new(callback));
        self
    }

    /// Returns the followed wallets.
    #[must_use]
    pub fn wallets(&self) -> &[Pubkey] {
        &self.wallets
    }

    /// Adds a position to monitor.
    ///
    /// # Errors
    /// Returns an error if the position cannot be read or valued.
    pub async fn add_position(&self, position_address: &str) -> anyhow::Result<()> {
        let address: Pubkey = position_address
            .parse()
            .context("Invalid position address")?;
        let _updating = self.updating.lock().await;
        self.refresh(&[(address, None)]).await?;

        info!(position = position_address, "Added position to monitor");

        Ok(())
    }

    /// Inserts an already loaded position, bypassing the RPC.
    #[cfg(test)]
    pub(crate) async fn insert_for_test(&self, position: MonitoredPosition) {
        self.positions
            .write()
            .await
            .insert(position.address, position);
        *self.updated_at.write().await = Some(chrono::Utc::now());
    }

    /// Removes a position from monitoring.
    pub async fn remove_position(&self, position_address: &Pubkey) {
        let known = {
            let mut tracker = self.pnl_tracker.lock().await;
            tracker.finish(position_address);
            self.save_realized(&mut tracker).await;
            let saved = !tracker
                .realized()
                .iter()
                .any(|r| r.position == *position_address);
            // If its result was not saved, the baseline is needed to try again
            if self.is_leader()
                && saved
                && let Err(e) = self.baselines.remove(position_address).await
            {
                warn!(position = %position_address, error = %e, "Failed to forget the baseline");
            }
            self.positions.write().await.remove(position_address)
        };
        self.rules.lock().await.forget(position_address);
        if known.is_none() {
            return;
        }

        info!(
            position = %position_address,
            "Removed position from monitor"
        );
        self.emit(MonitorEvent::Removed(*position_address));
    }

    /// Gets all monitored positions.
    pub async fn get_positions(&self) -> Vec<MonitoredPosition> {
        let positions = self.positions.read().await;
        positions.values().cloned().collect()
    }

    /// Gets the positions of a pool, open and over. A position is never in both lists,
    /// nor missing from them.
    ///
    /// # Errors
    /// Returns an error if the store fails.
    pub async fn pool_positions(&self, pool: &Pubkey) -> anyhow::Result<PoolPositions> {
        let tracker = self.pnl_tracker.lock().await;
        let mut realized = self.baselines.realized(pool).await?;
        for result in tracker.realized().iter().filter(|r| r.pool == *pool) {
            if !realized
                .iter()
                .any(|r| (r.position, r.since) == (result.position, result.since))
            {
                realized.insert(0, result.clone());
            }
        }
        let positions = self.positions.read().await;
        let open = positions.values().filter(|p| p.pool == *pool);
        Ok(PoolPositions {
            open: open.cloned().collect(),
            realized,
            updated_at: *self.updated_at.read().await,
        })
    }

    /// Gets a specific position.
    pub async fn get_position(&self, address: &Pubkey) -> Option<MonitoredPosition> {
        let positions = self.positions.read().await;
        positions.get(address).cloned()
    }

    /// Discovers the positions of the wallets and updates all of them.
    ///
    /// # Errors
    /// Returns an error if any wallet or position failed. The rest are updated.
    pub async fn update_all(&self) -> anyhow::Result<()> {
        let _updating = self.updating.lock().await;
        let mut errors = Vec::new();

        // Positions added by hand, or found before
        let mut targets: HashMap<Pubkey, Option<Pubkey>> = self
            .positions
            .read()
            .await
            .values()
            .map(|p| (p.address, p.on_chain.owner))
            .collect();

        for wallet in &self.wallets {
            match self.position_reader.get_positions_by_owner(wallet).await {
                Ok(found) => {
                    let found: HashSet<Pubkey> = found.into_iter().collect();
                    let owned = targets
                        .iter()
                        .filter(|(_, owner)| **owner == Some(*wallet))
                        .map(|(address, _)| *address);
                    // Some can have been closed while nobody was looking
                    let gone: HashSet<Pubkey> = owned
                        .chain(self.pnl_tracker.lock().await.owned_by(wallet))
                        .filter(|address| !found.contains(address))
                        .collect();
                    for address in gone {
                        targets.remove(&address);
                        self.remove_position(&address).await;
                    }
                    targets.extend(found.into_iter().map(|address| (address, Some(*wallet))));
                }
                Err(e) => {
                    warn!(wallet = %wallet, error = %e, "Failed to discover positions");
                    errors.push(format!("wallet {wallet}: {e:#}"));
                }
            }
        }

        let targets: Vec<_> = targets.into_iter().collect();
        if let Err(e) = self.refresh(&targets).await {
            errors.push(format!("{e:#}"));
        }

        let accounts: BTreeSet<Pubkey> = self
            .positions
            .read()
            .await
            .values()
            .flat_map(|p| [p.address, p.pool])
            .collect();
        self.accounts.send_if_modified(|current| {
            let changed = *current != accounts;
            *current = accounts;
            changed
        });

        if !errors.is_empty() {
            anyhow::bail!(errors.join("; "));
        }
        *self.updated_at.write().await = Some(chrono::Utc::now());
        Ok(())
    }

    /// Updates now, instead of in the next cycle of [`Self::run`].
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Updates as soon as a position changes, or the price enters or leaves its
    /// range. It never returns.
    pub async fn follow(&self, listener: &AccountListener) {
        let (sender, mut updates) = mpsc::channel(256);
        let react = async {
            while let Some(update) = updates.recv().await {
                if self.matters(&update).await {
                    self.wake();
                }
            }
        };
        tokio::join!(listener.run(self.accounts.subscribe(), sender), react);
    }

    /// Whether an account change must be seen now. A pool changes with every swap.
    async fn matters(&self, update: &AccountUpdate) -> bool {
        let positions = self.positions.read().await;
        if positions.contains_key(&update.address) {
            return true;
        }
        let address = update.address.to_string();
        let Ok(pool) = WhirlpoolState::from_account(&update.account, &address) else {
            return false;
        };
        positions
            .values()
            .filter(|p| p.pool == update.address)
            .any(|p| {
                pool.is_tick_in_range(p.on_chain.tick_lower, p.on_chain.tick_upper) != p.in_range
            })
    }

    /// Reads, values and stores positions, given with their owner if known.
    async fn refresh(&self, targets: &[(Pubkey, Option<Pubkey>)]) -> anyhow::Result<()> {
        let mut errors = Vec::new();
        let mut snapshots = Vec::with_capacity(targets.len());

        for (address, owner) in targets {
            match self.position_reader.get_snapshot(address).await {
                Ok(mut snapshot) => {
                    snapshot.position.owner = *owner;
                    snapshots.push(snapshot);
                }
                Err(e) => {
                    warn!(position = %address, error = %e, "Failed to read position");
                    errors.push(format!("position {address}: {e:#}"));
                }
            }
        }

        // Without the saved baselines, valuing would start new ones and lose the
        // PnL: it is better to keep the last values for now
        let saved = match self.baselines.load().await {
            Ok(saved) => saved,
            Err(e) => {
                warn!(error = %e, "Failed to load the PnL baselines");
                errors.push(format!("baselines: {e:#}"));
                for snapshot in snapshots {
                    self.apply(snapshot, &HashMap::new()).await;
                }
                anyhow::bail!(errors.join("; "));
            }
        };
        {
            let mut tracker = self.pnl_tracker.lock().await;
            tracker.restore(saved.clone());
            // Their last values are still better
            let positions = self.positions.read().await;
            snapshots.retain(|snapshot| {
                let old = tracker.is_old(snapshot);
                let address = snapshot.position.address;
                if old && !positions.contains_key(&address) {
                    // After a restart there are no last values: the PnL is not complete
                    errors.push(format!("position {address}: the RPC node is behind"));
                }
                !old
            });
        }

        let prices = match self.fetch_prices(&snapshots).await {
            Ok(prices) => prices,
            Err(e) => {
                warn!(error = %e, "Failed to get prices");
                errors.push(format!("prices: {e:#}"));
                HashMap::new()
            }
        };

        for snapshot in snapshots {
            let address = snapshot.position.address;
            self.apply(snapshot, &prices).await;
            if let Err(e) = self.save_baseline(&address, saved.get(&address)).await {
                warn!(position = %address, error = %e, "Failed to save the baseline");
                errors.push(format!("baseline {address}: {e:#}"));
            }
        }

        if !errors.is_empty() {
            anyhow::bail!(errors.join("; "));
        }
        Ok(())
    }

    /// Saves the baseline of a position if it is not the saved one.
    async fn save_baseline(
        &self,
        position: &Pubkey,
        saved: Option<&PnLBaseline>,
    ) -> anyhow::Result<()> {
        if !self.is_leader() {
            return Ok(());
        }
        let tracker = self.pnl_tracker.lock().await;
        // The new baseline would hide a result that is not saved yet
        if tracker.realized().iter().any(|r| r.position == *position) {
            anyhow::bail!("its last result is not saved");
        }
        match tracker.baseline(position) {
            Some(current) if saved != Some(current) => self.baselines.save(position, current).await,
            _ => Ok(()),
        }
    }

    /// Saves the results of the positions that are over. The ones that fail stay in
    /// the tracker.
    async fn save_realized(&self, tracker: &mut PnLTracker) {
        let results = tracker.take_realized();
        // The leader sees the same changes, and saves them
        if !self.is_leader() {
            return;
        }
        let mut failed = Vec::new();
        for result in results {
            if let Err(e) = self.baselines.record(&result).await {
                warn!(position = %result.position, error = %e, "Failed to save the PnL");
                failed.push(result);
            }
        }
        tracker.put_back(failed);
    }

    fn is_leader(&self) -> bool {
        self.leader.load(Ordering::Relaxed)
    }

    /// Gets the prices of every token in the snapshots.
    async fn fetch_prices(
        &self,
        snapshots: &[PositionSnapshot],
    ) -> anyhow::Result<HashMap<Pubkey, Decimal>> {
        let Some(source) = &self.prices else {
            return Ok(HashMap::new());
        };
        let mints: HashSet<Pubkey> = snapshots
            .iter()
            .flat_map(|s| {
                let rewards = s.rewards.iter().map(|r| r.mint);
                [s.pool.token_mint_a, s.pool.token_mint_b]
                    .into_iter()
                    .chain(rewards)
            })
            .collect();
        if mints.is_empty() {
            return Ok(HashMap::new());
        }
        let mints: Vec<Pubkey> = mints.into_iter().collect();
        source.usd_prices(&mints).await
    }

    /// Stores a snapshot and sends its alerts.
    async fn apply(&self, snapshot: PositionSnapshot, prices: &HashMap<Pubkey, Decimal>) {
        let now = chrono::Utc::now();
        let address = snapshot.position.address;
        let in_range = snapshot
            .pool
            .is_tick_in_range(snapshot.position.tick_lower, snapshot.position.tick_upper);
        let previous = self.get_position(&address).await;

        // Held until the position is stored: see `pool_positions`
        let mut tracker = self.pnl_tracker.lock().await;
        let valued = tracker.update(&snapshot, prices, now);
        self.save_realized(&mut tracker).await;
        // Without prices keep the last value: `valued_at` tells how old it is
        let fresh = valued.is_some();
        let pnl = valued.unwrap_or_else(|| {
            debug!(position = %address, "Position not valued");
            previous.as_ref().map(|p| p.pnl.clone()).unwrap_or_default()
        });

        let position = MonitoredPosition {
            address,
            pool: snapshot.position.pool,
            on_chain: snapshot.position,
            pnl,
            in_range,
            last_updated: now,
        };
        self.positions
            .write()
            .await
            .insert(address, position.clone());
        drop(tracker);

        let context = RuleContext {
            position: address,
            pool: position.pool,
            in_range,
            was_in_range: previous.map_or(in_range, |p| p.in_range),
            pnl: if fresh {
                position.pnl.clone()
            } else {
                PositionPnL::default()
            },
            hours_since_rebalance: 0,
        };
        self.emit(MonitorEvent::Updated(Box::new(position)));

        let alerts = self.rules.lock().await.evaluate(&context);
        for alert in alerts {
            self.notify(alert).await;
        }
    }

    /// Sends an alert to every channel.
    pub async fn notify(&self, alert: Alert) {
        if self.is_leader() {
            self.notifiers.notify_all(&alert).await;
        }
        self.emit(MonitorEvent::Alert(Box::new(alert)));
    }

    fn emit(&self, event: MonitorEvent) {
        if let Some(callback) = &self.on_event {
            callback(event);
        }
    }

    /// Runs the monitoring loop, reporting each cycle to the circuit breaker.
    ///
    /// Reading is safe, so it keeps going while the breaker is open: that is how
    /// the breaker finds out that the problem is over.
    pub async fn run(&self, breaker: &CircuitBreaker) {
        // An interval of zero panics
        let period = Duration::from_secs(self.config.poll_interval_secs.max(1));
        let mut ticker = interval(period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

        info!(
            interval_secs = period.as_secs(),
            wallets = self.wallets.len(),
            "Starting position monitor"
        );

        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                () = self.wake.notified() => {
                    // Several accounts change in the same transaction
                    sleep(Duration::from_secs(1)).await;
                }
            }
            // Moves an open breaker to half open once its timeout is over
            breaker.is_allowed().await;

            match self.update_all().await {
                Ok(()) => breaker.record_success().await,
                Err(e) => {
                    error!(error = %e, "Monitor update failed");
                    breaker.record_failure().await;
                }
            }
        }
    }

    /// Gets aggregate portfolio metrics.
    pub async fn get_portfolio_metrics(&self) -> PortfolioMetrics {
        let positions = self.positions.read().await;

        let mut metrics = PortfolioMetrics::default();

        for pos in positions.values() {
            metrics.total_positions += 1;
            metrics.total_value_usd += pos.pnl.current_value_usd;
            metrics.total_fees_usd += pos.pnl.fees_usd;
            metrics.total_pnl_usd += pos.pnl.net_pnl_usd;

            if pos.in_range {
                metrics.positions_in_range += 1;
            }
        }

        if metrics.total_positions > 0 {
            metrics.avg_il_pct = positions.values().map(|p| p.pnl.il_pct).sum::<Decimal>()
                / Decimal::from(metrics.total_positions);
        }

        metrics
    }
}

/// Aggregate portfolio metrics.
#[derive(Debug, Clone, Default)]
pub struct PortfolioMetrics {
    /// Total number of positions.
    pub total_positions: u32,
    /// Positions currently in range.
    pub positions_in_range: u32,
    /// Total portfolio value in USD.
    pub total_value_usd: Decimal,
    /// Total fees earned in USD.
    pub total_fees_usd: Decimal,
    /// Total PnL in USD.
    pub total_pnl_usd: Decimal,
    /// Average IL percentage.
    pub avg_il_pct: Decimal,
}

#[cfg(test)]
mod tests {
    use super::super::pnl_tracker::tests::{prices as usd_prices, snapshot};
    use super::*;
    use crate::alerts::AlertType;
    use crate::emergency::{CircuitBreakerConfig, CircuitState};
    use rust_decimal_macros::dec;
    use std::sync::Mutex as StdMutex;

    type Events = Arc<StdMutex<Vec<MonitorEvent>>>;

    fn monitor() -> (PositionMonitor, Events) {
        // Nothing listens on port 1, so every RPC call fails
        let provider = Arc::new(RpcProvider::new(RpcConfig {
            primary_url: "http://127.0.0.1:1".to_string(),
            max_retries: 0,
            ..RpcConfig::default()
        }));
        let events = Events::default();
        let sink = events.clone();
        let monitor = PositionMonitor::new(provider, MonitorConfig::default())
            .with_event_callback(move |event| sink.lock().unwrap().push(event));
        (monitor, events)
    }

    fn prices(snapshot: &PositionSnapshot) -> HashMap<Pubkey, Decimal> {
        usd_prices(snapshot, dec!(50), dec!(1))
    }

    #[tokio::test]
    async fn leaving_the_range_sends_one_alert() {
        let (monitor, events) = monitor();
        let mut snapshot = snapshot(1_000_000_000, 0);
        let prices = prices(&snapshot);

        monitor.apply(snapshot.clone(), &prices).await;
        snapshot.pool.tick_current = 64;
        monitor.apply(snapshot.clone(), &prices).await;
        monitor.apply(snapshot.clone(), &prices).await;

        let events = events.lock().unwrap();
        let alerts: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                MonitorEvent::Alert(alert) => Some(alert.alert_type.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(alerts, [AlertType::RangeExit]);
    }

    #[tokio::test]
    async fn positions_without_prices_have_no_value() {
        let (monitor, _) = monitor();
        let snapshot = snapshot(1_000_000_000, 0);
        let address = snapshot.position.address;

        monitor.apply(snapshot.clone(), &HashMap::new()).await;
        let position = monitor.get_position(&address).await.unwrap();
        assert!(position.pnl.valued_at.is_none());

        monitor.apply(snapshot.clone(), &prices(&snapshot)).await;
        let valued = monitor.get_position(&address).await.unwrap().pnl;
        assert_eq!(valued.current_value_usd, dec!(50));

        // Losing the prices keeps the last value and its date
        monitor.apply(snapshot, &HashMap::new()).await;
        let stale = monitor.get_position(&address).await.unwrap().pnl;
        assert_eq!(stale.valued_at, valued.valued_at);
    }

    #[tokio::test]
    async fn only_the_leader_saves_baselines() {
        let store = Arc::new(MemoryBaselineStore::default());
        let leader = Arc::new(AtomicBool::new(false));
        let monitor = monitor()
            .0
            .with_baselines(store.clone())
            .with_leader_flag(leader.clone());
        let snapshot = snapshot(1_000_000_000, 0);
        let address = snapshot.position.address;
        monitor.apply(snapshot.clone(), &prices(&snapshot)).await;

        monitor.save_baseline(&address, None).await.unwrap();
        assert!(store.load().await.unwrap().is_empty());

        leader.store(true, Ordering::Relaxed);
        monitor.save_baseline(&address, None).await.unwrap();
        assert!(store.load().await.unwrap().contains_key(&address));

        monitor.remove_position(&address).await;
        assert!(store.load().await.unwrap().is_empty());
        assert_eq!(
            store.realized(&snapshot.position.pool).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn the_pnl_of_a_pool_is_the_same_after_closing_a_position() {
        let monitor = monitor().0;
        let snapshot = snapshot(1_000_000_000, 0);
        let pool = snapshot.position.pool;
        monitor.apply(snapshot.clone(), &prices(&snapshot)).await;
        let cheaper = usd_prices(&snapshot, dec!(40), dec!(1));
        monitor.apply(snapshot.clone(), &cheaper).await;

        let before = monitor.pool_positions(&pool).await.unwrap();
        assert_eq!(before.open[0].pnl.net_pnl_usd, dec!(-10));
        assert!(before.realized.is_empty());

        monitor.remove_position(&snapshot.position.address).await;
        let after = monitor.pool_positions(&pool).await.unwrap();
        assert!(after.open.is_empty());
        assert_eq!(after.realized[0].net_usd(), dec!(-10));
    }

    #[tokio::test(start_paused = true)]
    async fn failures_open_the_circuit_breaker() {
        let (monitor, _) = monitor();
        let monitor = monitor.with_wallets(vec![Pubkey::new_unique()]);
        let breaker = CircuitBreaker::new(CircuitBreakerConfig::default());

        let _ = tokio::time::timeout(Duration::from_secs(600), monitor.run(&breaker)).await;

        assert_ne!(breaker.state().await, CircuitState::Closed);
    }
}
