//! What a strategy decided, and why.

use crate::operations::{as_string, optional_key};
use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use tokio::sync::Mutex;
use uuid::Uuid;

/// What happened with a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// There was nothing to do.
    Held,
    /// A rebalance that its fees would not pay soon enough.
    Delayed,
    /// The strategy only logs its decisions.
    Logged,
    /// Dry run: the first transaction would work.
    Simulated,
    /// It was executed.
    Done,
    /// It was started, and it continues later.
    Started,
    /// It could not be done.
    Failed,
    /// The position is of another wallet.
    Ignored,
}

impl Outcome {
    /// Name of the outcome.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Delayed => "delayed",
            Self::Logged => "logged",
            Self::Simulated => "simulated",
            Self::Done => "done",
            Self::Started => "started",
            Self::Failed => "failed",
            Self::Ignored => "ignored",
        }
    }
}

/// A decision about a position. If it is repeated, it is the same record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRecord {
    /// Identifier.
    pub id: Uuid,
    /// Position.
    #[serde(with = "as_string")]
    pub position: Pubkey,
    /// Action: hold, rebalance, close or collect.
    pub action: String,
    /// Why, with the last values.
    pub reason: String,
    /// What happened.
    pub outcome: Outcome,
    /// More about the outcome: the error, or the cost of a rebalance.
    pub detail: Option<String>,
    /// Operation that it started.
    pub operation: Option<Uuid>,
    /// Address of the position that replaced it.
    #[serde(with = "optional_key")]
    pub new_position: Option<Pubkey>,
    /// First time.
    pub first_at: DateTime<Utc>,
    /// Last time.
    pub last_at: DateTime<Utc>,
    /// Times in a row.
    pub times: u32,
}

/// Keeps the decisions of a strategy, and what it needs after a restart.
#[async_trait]
pub trait StrategyJournal: Send + Sync {
    /// Saves a decision, replacing the one with the same identifier.
    async fn record(&self, decision: &DecisionRecord) -> Result<()>;
    /// Returns the PnL that the pool had when the strategy started. The first time,
    /// it saves the current one.
    async fn starting_pnl(&self, current: Decimal) -> Result<Decimal>;
    /// Stops the strategy for good: it reached its maximum loss.
    async fn halt(&self) -> Result<()>;
}

/// A journal in memory, that only remembers the starting PnL.
#[derive(Default)]
pub struct MemoryJournal(Mutex<Option<Decimal>>);

#[async_trait]
impl StrategyJournal for MemoryJournal {
    async fn record(&self, _: &DecisionRecord) -> Result<()> {
        Ok(())
    }

    async fn starting_pnl(&self, current: Decimal) -> Result<Decimal> {
        Ok(*self.0.lock().await.get_or_insert(current))
    }

    async fn halt(&self) -> Result<()> {
        Ok(())
    }
}
