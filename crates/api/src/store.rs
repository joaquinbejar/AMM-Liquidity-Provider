//! Where strategies are kept, and which replica executes them.

use crate::error::ApiError;
use crate::models::{CreateStrategyRequest, StrategyParameters, StrategyResponse};
use async_trait::async_trait;
use chrono::{DateTime, SubsecRound, Utc};
use clmm_lp_data::prelude::{
    BaselineRepository, Database, DecisionRepository, LeaderLock, OperationRecord,
    OperationRepository, StrategyRecord,
};
use clmm_lp_execution::prelude::{
    BaselineStore, DecisionRecord, Operation, OperationStore, PnLBaseline, PoolTotals, RealizedPnL,
    StrategyJournal,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tokio::time::timeout;
use tracing::warn;
use uuid::Uuid;

/// Time that the database has to confirm the leader lock.
const LOCK_TIMEOUT: Duration = Duration::from_secs(3);

/// Error of the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Another running strategy manages the same pool.
    #[error("another running strategy manages this pool")]
    PoolTaken,
    /// The database failed.
    #[error("database error: {0}")]
    Database(sqlx::Error),
    /// A stored strategy cannot be read.
    #[error("stored strategy {0} is not valid: {1}")]
    Invalid(Uuid, serde_json::Error),
}

impl From<sqlx::Error> for StoreError {
    fn from(error: sqlx::Error) -> Self {
        // The only unique index that a request can violate
        match error.as_database_error() {
            Some(e) if e.is_unique_violation() => Self::PoolTaken,
            _ => Self::Database(error),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::PoolTaken => Self::Conflict(error.to_string()),
            StoreError::Database(e) => {
                // The details are for the operator, not for the client
                warn!(error = %e, "Database error");
                Self::ServiceUnavailable("The database is not available".to_string())
            }
            StoreError::Invalid(..) => Self::Internal(error.to_string()),
        }
    }
}

/// A strategy and its state.
#[derive(Debug, Clone)]
pub struct Strategy {
    /// Identifier.
    pub id: Uuid,
    /// Configuration.
    pub settings: CreateStrategyRequest,
    /// Whether it must be running.
    pub running: bool,
    /// PnL in USD that its pool had when it was started. `None` until its first
    /// evaluation.
    pub pnl_start: Option<Decimal>,
    /// Whose positions `pnl_start` counts. See [`pnl_scope`].
    pub pnl_scope: Option<String>,
    /// Creation time.
    pub created_at: DateTime<Utc>,
    /// Time of the last change.
    pub updated_at: DateTime<Utc>,
}

impl Strategy {
    /// Creates a stopped strategy.
    #[must_use]
    pub fn new(settings: CreateStrategyRequest) -> Self {
        let now = now();
        Self {
            id: Uuid::new_v4(),
            settings,
            running: false,
            pnl_start: None,
            pnl_scope: None,
            created_at: now,
            updated_at: now,
        }
    }
}

impl From<Strategy> for StrategyResponse {
    fn from(strategy: Strategy) -> Self {
        let settings = strategy.settings;
        Self {
            id: strategy.id.to_string(),
            name: settings.name,
            description: settings.description,
            pool_address: settings.pool_address,
            strategy_type: settings.strategy_type,
            parameters: settings.parameters,
            running: strategy.running,
            auto_execute: settings.auto_execute,
            dry_run: settings.dry_run,
            created_at: strategy.created_at,
            updated_at: strategy.updated_at,
        }
    }
}

/// Part of the configuration without a column of its own.
#[derive(Serialize, Deserialize)]
struct StoredConfig {
    parameters: StrategyParameters,
    auto_execute: bool,
    dry_run: bool,
}

impl TryFrom<StrategyRecord> for Strategy {
    type Error = StoreError;

    fn try_from(record: StrategyRecord) -> Result<Self, StoreError> {
        let invalid = |e| StoreError::Invalid(record.id, e);
        let config: StoredConfig = serde_json::from_value(record.config).map_err(invalid)?;
        let strategy_type = serde_json::from_value(record.strategy_type.into()).map_err(invalid)?;
        Ok(Self {
            id: record.id,
            settings: CreateStrategyRequest {
                name: record.name,
                description: record.description,
                pool_address: record.pool_address,
                strategy_type,
                parameters: config.parameters,
                auto_execute: config.auto_execute,
                dry_run: config.dry_run,
            },
            running: record.is_active,
            pnl_start: record.pnl_start,
            pnl_scope: record.pnl_scope,
            created_at: record.created_at,
            updated_at: record.updated_at,
        })
    }
}

impl From<&Strategy> for StrategyRecord {
    fn from(strategy: &Strategy) -> Self {
        let settings = &strategy.settings;
        Self {
            id: strategy.id,
            name: settings.name.clone(),
            description: settings.description.clone(),
            strategy_type: settings.strategy_type.as_str().to_string(),
            pool_address: settings.pool_address.clone(),
            config: serde_json::json!(StoredConfig {
                parameters: settings.parameters.clone(),
                auto_execute: settings.auto_execute,
                dry_run: settings.dry_run,
            }),
            is_active: strategy.running,
            pnl_start: strategy.pnl_start,
            pnl_scope: strategy.pnl_scope.clone(),
            created_at: strategy.created_at,
            updated_at: strategy.updated_at,
        }
    }
}

/// The current time, with the precision of PostgreSQL.
fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(6)
}

/// Strategies, in PostgreSQL or in memory.
pub enum StrategyStore {
    /// Lost on restart, and only valid for a single replica.
    Memory(RwLock<HashMap<Uuid, Strategy>>),
    /// Shared by every replica.
    Postgres {
        /// Database.
        database: Database,
        /// Held while this replica is the one that executes strategies.
        lock: Mutex<Option<LeaderLock>>,
    },
}

impl StrategyStore {
    /// Creates a store in the database, or in memory without one.
    #[must_use]
    pub fn new(database: Option<Database>) -> Self {
        match database {
            Some(database) => Self::Postgres {
                database,
                lock: Mutex::new(None),
            },
            None => Self::Memory(RwLock::default()),
        }
    }

    /// Returns every strategy, oldest first.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn list(&self) -> Result<Vec<Strategy>, StoreError> {
        match self {
            Self::Memory(strategies) => {
                let mut list: Vec<_> = strategies.read().await.values().cloned().collect();
                list.sort_by_key(|s| (s.created_at, s.id));
                Ok(list)
            }
            Self::Postgres { database, .. } => database
                .strategies()
                .find_all()
                .await?
                .into_iter()
                .map(Strategy::try_from)
                .collect(),
        }
    }

    /// Finds a strategy.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn get(&self, id: Uuid) -> Result<Option<Strategy>, StoreError> {
        match self {
            Self::Memory(strategies) => Ok(strategies.read().await.get(&id).cloned()),
            Self::Postgres { database, .. } => database
                .strategies()
                .find(id)
                .await?
                .map(Strategy::try_from)
                .transpose(),
        }
    }

    /// Adds a strategy.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn insert(&self, strategy: &Strategy) -> Result<(), StoreError> {
        match self {
            Self::Memory(strategies) => {
                strategies
                    .write()
                    .await
                    .insert(strategy.id, strategy.clone());
            }
            Self::Postgres { database, .. } => {
                database.strategies().insert(&strategy.into()).await?;
            }
        }
        Ok(())
    }

    /// Replaces the configuration of a strategy, if it exists.
    ///
    /// # Errors
    /// Returns an error if the database fails, or if it is running and the new
    /// pool is taken.
    pub async fn update(
        &self,
        id: Uuid,
        settings: CreateStrategyRequest,
    ) -> Result<Option<Strategy>, StoreError> {
        match self {
            Self::Memory(strategies) => {
                let mut strategies = strategies.write().await;
                let Some(running) = strategies.get(&id).map(|s| s.running) else {
                    return Ok(None);
                };
                if running && is_taken(&strategies, id, &settings.pool_address) {
                    return Err(StoreError::PoolTaken);
                }
                Ok(strategies.get_mut(&id).map(|strategy| {
                    // Its PnL starts again if it manages other positions
                    let manages = |s: &CreateStrategyRequest| (s.pool_address.clone(), s.dry_run);
                    if manages(&strategy.settings) != manages(&settings) {
                        strategy.pnl_start = None;
                    }
                    strategy.settings = settings;
                    strategy.updated_at = now();
                    strategy.clone()
                }))
            }
            Self::Postgres { database, .. } => {
                let strategy = Strategy {
                    id,
                    ..Strategy::new(settings)
                };
                if !database.strategies().update(&(&strategy).into()).await? {
                    return Ok(None);
                }
                self.get(id).await
            }
        }
    }

    /// Sets whether a strategy must be running. Returns `false` if it does not
    /// exist or was already like that.
    ///
    /// # Errors
    /// Returns an error if the database fails, or if its pool is taken.
    pub async fn set_running(&self, id: Uuid, running: bool) -> Result<bool, StoreError> {
        match self {
            Self::Memory(strategies) => {
                let mut strategies = strategies.write().await;
                let pool = match strategies.get(&id) {
                    Some(s) if s.running != running => s.settings.pool_address.clone(),
                    _ => return Ok(false),
                };
                if running && is_taken(&strategies, id, &pool) {
                    return Err(StoreError::PoolTaken);
                }
                if let Some(strategy) = strategies.get_mut(&id) {
                    strategy.running = running;
                    if running {
                        strategy.pnl_start = None;
                    }
                    strategy.updated_at = now();
                }
                Ok(true)
            }
            Self::Postgres { database, .. } => {
                Ok(database.strategies().set_active(id, running).await?)
            }
        }
    }

    /// Saves the PnL that the pool had when a strategy was started, if it is not known
    /// yet or it is of another `scope`, and returns the saved one. `None` if the strategy
    /// changed since `version`.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn start_pnl(
        &self,
        id: Uuid,
        version: DateTime<Utc>,
        scope: &str,
        pnl: Decimal,
    ) -> Result<Option<Decimal>, StoreError> {
        match self {
            Self::Memory(strategies) => {
                let mut strategies = strategies.write().await;
                let strategy = strategies.get_mut(&id);
                Ok(strategy.filter(|s| s.updated_at == version).map(|s| {
                    if s.pnl_scope.as_deref() != Some(scope) {
                        s.pnl_scope = Some(scope.to_string());
                        s.pnl_start = None;
                    }
                    *s.pnl_start.get_or_insert(pnl)
                }))
            }
            Self::Postgres { database, .. } => Ok(database
                .strategies()
                .start_pnl(id, version, scope, pnl)
                .await?),
        }
    }

    /// Deletes a strategy. Returns `false` if it does not exist.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn delete(&self, id: Uuid) -> Result<bool, StoreError> {
        match self {
            Self::Memory(strategies) => Ok(strategies.write().await.remove(&id).is_some()),
            Self::Postgres { database, .. } => Ok(database.strategies().delete(id).await?),
        }
    }

    /// Checks the database. `None` if there is none.
    pub async fn is_healthy(&self) -> Option<bool> {
        match self {
            Self::Memory(_) => None,
            Self::Postgres { database, .. } => Some(database.ping().await.is_ok()),
        }
    }

    /// Tries to be, or to keep being, the only replica that executes strategies.
    pub async fn lead(&self) -> bool {
        let Self::Postgres { database, lock } = self else {
            return true;
        };
        let mut lock = lock.lock().await;
        // Without an answer, PostgreSQL may have already given the lock to another
        // replica: only a confirmed lock counts
        if let Some(held) = lock.as_mut()
            && timeout(LOCK_TIMEOUT, held.is_held()).await.unwrap_or(false)
        {
            return true;
        }
        // Closes the connection of a lock that did not answer
        *lock = None;
        *lock = match timeout(LOCK_TIMEOUT, LeaderLock::try_acquire(database)).await {
            Ok(Ok(acquired)) => acquired,
            Ok(Err(e)) => {
                warn!(error = %e, "Cannot check which replica executes strategies");
                None
            }
            Err(_) => {
                warn!("The database does not answer: this replica does not execute strategies");
                None
            }
        };
        lock.is_some()
    }

    /// Lets another replica execute strategies.
    pub async fn step_down(&self) {
        if let Self::Postgres { lock, .. } = self
            && let Some(held) = lock.lock().await.take()
            && let Err(e) = held.release().await
        {
            warn!(error = %e, "Failed to release the leader lock");
        }
    }
}

/// Whether another running strategy manages the pool.
fn is_taken(strategies: &HashMap<Uuid, Strategy>, id: Uuid, pool: &str) -> bool {
    strategies
        .values()
        .any(|s| s.id != id && s.running && s.settings.pool_address == pool)
}

/// Decisions of each strategy kept in memory.
const MEMORY_DECISIONS: usize = 500;

/// Decisions of the strategies, in PostgreSQL or in memory.
pub enum DecisionStore {
    /// Lost on restart.
    Memory(Mutex<HashMap<Uuid, VecDeque<DecisionRecord>>>),
    /// Shared by every replica.
    Postgres(DecisionRepository),
}

impl DecisionStore {
    /// Creates a store in the database, or in memory without one.
    #[must_use]
    pub fn new(database: Option<&Database>) -> Self {
        match database {
            Some(database) => Self::Postgres(database.decisions()),
            None => Self::Memory(Mutex::default()),
        }
    }

    /// Saves a decision, replacing the one with the same identifier.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn save(&self, strategy: Uuid, decision: &DecisionRecord) -> anyhow::Result<()> {
        match self {
            Self::Memory(decisions) => {
                let mut decisions = decisions.lock().await;
                let decisions = decisions.entry(strategy).or_default();
                decisions.retain(|d| d.id != decision.id);
                decisions.push_front(decision.clone());
                decisions.truncate(MEMORY_DECISIONS);
            }
            Self::Postgres(repository) => {
                let value = serde_json::to_value(decision)?;
                repository
                    .save(decision.id, strategy, decision.last_at, &value)
                    .await?;
            }
        }
        Ok(())
    }

    /// Returns the last decisions of a strategy, newest first.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn recent(&self, strategy: Uuid, limit: u32) -> anyhow::Result<Vec<DecisionRecord>> {
        match self {
            Self::Memory(decisions) => {
                let decisions = decisions.lock().await;
                let decisions = decisions.get(&strategy).into_iter().flatten();
                Ok(decisions.take(limit as usize).cloned().collect())
            }
            Self::Postgres(repository) => {
                let decisions = repository.find_recent(strategy, limit).await?;
                let decisions = decisions.into_iter().map(serde_json::from_value);
                Ok(decisions.collect::<Result<_, _>>()?)
            }
        }
    }
}

/// Whose positions count for the PnL of a strategy: the ones of a wallet, or all of them
/// in dry run. What a simulation lost must not close real positions.
pub(crate) fn pnl_scope(owner: Option<Pubkey>) -> String {
    owner.map_or_else(|| "dry run".to_string(), |wallet| wallet.to_string())
}

/// Journal of a strategy, as it was when its executor started.
pub(crate) struct Journal {
    pub strategies: Arc<StrategyStore>,
    pub decisions: Arc<DecisionStore>,
    pub id: Uuid,
    pub version: DateTime<Utc>,
    pub scope: String,
}

#[async_trait]
impl StrategyJournal for Journal {
    async fn record(&self, decision: &DecisionRecord) -> anyhow::Result<()> {
        self.decisions.save(self.id, decision).await
    }

    async fn starting_pnl(&self, current: Decimal) -> anyhow::Result<Decimal> {
        self.strategies
            .start_pnl(self.id, self.version, &self.scope, current)
            .await?
            .ok_or_else(|| anyhow::anyhow!("the strategy changed, and it will start again"))
    }

    async fn halt(&self) -> anyhow::Result<()> {
        self.strategies.set_running(self.id, false).await?;
        Ok(())
    }
}

/// PnL of the positions in PostgreSQL.
pub(crate) struct DatabaseBaselines(pub BaselineRepository);

#[async_trait]
impl BaselineStore for DatabaseBaselines {
    async fn load(&self) -> anyhow::Result<HashMap<Pubkey, PnLBaseline>> {
        let mut baselines = HashMap::new();
        for (address, value) in self.0.find_all().await? {
            match (address.parse(), serde_json::from_value(value)) {
                (Ok(address), Ok(baseline)) => {
                    baselines.insert(address, baseline);
                }
                _ => warn!(position = address, "Ignoring an invalid PnL baseline"),
            }
        }
        Ok(baselines)
    }

    async fn save(&self, position: &Pubkey, baseline: &PnLBaseline) -> anyhow::Result<()> {
        let value = serde_json::to_value(baseline)?;
        Ok(self.0.save(&position.to_string(), &value).await?)
    }

    async fn remove(&self, position: &Pubkey) -> anyhow::Result<()> {
        Ok(self.0.delete(&position.to_string()).await?)
    }

    async fn record(&self, result: &RealizedPnL) -> anyhow::Result<()> {
        let (position, pool) = (result.position.to_string(), result.pool.to_string());
        let period = (result.since, result.until);
        let value = serde_json::to_value(result)?;
        Ok(self
            .0
            .insert_result(&position, &pool, period, &value)
            .await?)
    }

    async fn realized(&self, pool: &Pubkey) -> anyhow::Result<Vec<RealizedPnL>> {
        let results = self.0.find_results(&pool.to_string()).await?;
        let results = results.into_iter().map(serde_json::from_value);
        Ok(results.collect::<Result<_, _>>()?)
    }
}

/// Operations in PostgreSQL.
pub(crate) struct DatabaseOperations(pub OperationRepository);

fn operation_record(operation: &Operation) -> anyhow::Result<OperationRecord> {
    Ok(OperationRecord {
        id: operation.id,
        kind: operation.request.kind().to_string(),
        status: operation.status.as_str().to_string(),
        pool_address: operation.pool.to_string(),
        position_address: operation.request.position().map(|p| p.to_string()),
        new_position_address: operation.new_position.map(|p| p.to_string()),
        fee_lamports: operation.fee_lamports.try_into()?,
        version: operation.version,
        state: serde_json::to_value(operation)?,
        created_at: operation.created_at,
        updated_at: operation.updated_at,
    })
}

fn read_operations(states: Vec<serde_json::Value>) -> anyhow::Result<Vec<Operation>> {
    let operations = states.into_iter().map(serde_json::from_value);
    Ok(operations.collect::<Result<_, _>>()?)
}

#[async_trait]
impl OperationStore for DatabaseOperations {
    async fn create(&self, operation: &Operation) -> anyhow::Result<bool> {
        Ok(self.0.insert(&operation_record(operation)?).await?)
    }

    async fn save(&self, operation: &Operation) -> anyhow::Result<bool> {
        Ok(self.0.update(&operation_record(operation)?).await?)
    }

    async fn get(&self, id: Uuid) -> anyhow::Result<Option<Operation>> {
        let state = self.0.find(id).await?;
        Ok(state.map(serde_json::from_value).transpose()?)
    }

    async fn recent(&self, limit: u32) -> anyhow::Result<Vec<Operation>> {
        read_operations(self.0.find_recent(limit).await?)
    }

    async fn running(&self) -> anyhow::Result<Vec<Operation>> {
        read_operations(self.0.find_running().await?)
    }

    async fn rebalanced_at(&self, position: &Pubkey) -> anyhow::Result<Option<DateTime<Utc>>> {
        Ok(self.0.rebalanced_at(&position.to_string()).await?)
    }

    async fn totals(&self, pool: &Pubkey) -> anyhow::Result<PoolTotals> {
        let (rebalances, lamports, cost_usd) = self.0.totals(&pool.to_string()).await?;
        Ok(PoolTotals {
            rebalances: rebalances.try_into()?,
            fee_lamports: lamports.try_into()?,
            cost_usd,
        })
    }
}
