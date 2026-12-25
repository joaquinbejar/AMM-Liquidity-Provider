//! Where operations are kept.

use super::{Operation, OperationRequest, OperationStatus};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Keeps the operations between restarts, and shares them between replicas.
#[async_trait]
pub trait OperationStore: Send + Sync {
    /// Adds an operation. Returns `false` if its position has another one
    /// running, or if it already exists.
    async fn create(&self, operation: &Operation) -> anyhow::Result<bool>;
    /// Saves the state of an operation. It must be durable when it returns. Returns
    /// `false`, without saving, if the stored version is not the previous one.
    async fn save(&self, operation: &Operation) -> anyhow::Result<bool>;
    /// Finds an operation.
    async fn get(&self, id: Uuid) -> anyhow::Result<Option<Operation>>;
    /// Returns the last operations, newest first.
    async fn recent(&self, limit: u32) -> anyhow::Result<Vec<Operation>>;
    /// Returns the operations that are not finished, oldest first.
    async fn running(&self) -> anyhow::Result<Vec<Operation>>;
    /// Returns when a rebalance opened this position, if one did.
    async fn rebalanced_at(&self, position: &Pubkey) -> anyhow::Result<Option<DateTime<Utc>>>;
    /// Returns what the operations of a pool did and cost.
    async fn totals(&self, pool: &Pubkey) -> anyhow::Result<PoolTotals>;
}

/// What the operations of a pool did and cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolTotals {
    /// Rebalances done.
    pub rebalances: u32,
    /// Fees of the transactions, in lamports.
    pub fee_lamports: u64,
    /// Fees and value lost in the swaps, in USD. It counts since 0.4.0.
    pub cost_usd: Decimal,
}

/// Operations in memory: a restart forgets them.
#[derive(Default)]
pub struct MemoryOperationStore(RwLock<HashMap<Uuid, Operation>>);

#[async_trait]
impl OperationStore for MemoryOperationStore {
    async fn create(&self, operation: &Operation) -> anyhow::Result<bool> {
        let mut operations = self.0.write().await;
        let position = operation.request.position();
        let busy = operations.values().any(|other| {
            other.status == OperationStatus::Running
                && position.is_some()
                && other.request.position() == position
        });
        if busy || operations.contains_key(&operation.id) {
            return Ok(false);
        }
        operations.insert(operation.id, operation.clone());
        Ok(true)
    }

    async fn save(&self, operation: &Operation) -> anyhow::Result<bool> {
        let mut operations = self.0.write().await;
        let current = operations
            .get_mut(&operation.id)
            .filter(|stored| stored.version + 1 == operation.version);
        Ok(match current {
            Some(stored) => {
                *stored = operation.clone();
                true
            }
            None => false,
        })
    }

    async fn get(&self, id: Uuid) -> anyhow::Result<Option<Operation>> {
        Ok(self.0.read().await.get(&id).cloned())
    }

    async fn recent(&self, limit: u32) -> anyhow::Result<Vec<Operation>> {
        let mut operations: Vec<_> = self.0.read().await.values().cloned().collect();
        operations.sort_by_key(|o| std::cmp::Reverse(o.created_at));
        operations.truncate(limit as usize);
        Ok(operations)
    }

    async fn running(&self) -> anyhow::Result<Vec<Operation>> {
        let operations = self.0.read().await;
        let mut running: Vec<_> = operations
            .values()
            .filter(|o| o.status == OperationStatus::Running)
            .cloned()
            .collect();
        running.sort_by_key(|o| o.created_at);
        Ok(running)
    }

    async fn rebalanced_at(&self, position: &Pubkey) -> anyhow::Result<Option<DateTime<Utc>>> {
        Ok(self
            .0
            .read()
            .await
            .values()
            .find(|o| {
                o.status == OperationStatus::Done
                    && o.new_position == Some(*position)
                    && matches!(o.request, OperationRequest::Rebalance { .. })
            })
            .map(|o| o.updated_at))
    }

    async fn totals(&self, pool: &Pubkey) -> anyhow::Result<PoolTotals> {
        let operations = self.0.read().await;
        let mut totals = PoolTotals::default();
        for operation in operations.values().filter(|o| o.pool == *pool) {
            let rebalanced = operation.status == OperationStatus::Done
                && matches!(operation.request, OperationRequest::Rebalance { .. });
            totals.rebalances += u32::from(rebalanced);
            totals.fee_lamports += operation.fee_lamports;
            totals.cost_usd += operation.cost_usd;
        }
        Ok(totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_position_has_one_running_operation() {
        let store = MemoryOperationStore::default();
        let position = Pubkey::new_unique();
        let close = || {
            let request = OperationRequest::Close { position };
            Operation::new(
                request,
                Pubkey::new_unique(),
                Default::default(),
                50,
                String::new(),
            )
        };
        let mut first = close();

        assert!(store.create(&first).await.unwrap());
        assert!(!store.create(&close()).await.unwrap());

        first.status = OperationStatus::Failed;
        assert!(!store.save(&first).await.unwrap(), "same version");
        first.version += 1;
        assert!(store.save(&first).await.unwrap());
        assert!(store.create(&close()).await.unwrap());
        assert_eq!(store.running().await.unwrap().len(), 1);
    }
}
