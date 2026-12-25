//! Repository of the decisions of the strategies.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

/// Stores decisions, as opaque JSON. The ones of more than 90 days are deleted.
#[derive(Clone)]
pub struct DecisionRepository {
    pool: Arc<PgPool>,
}

impl DecisionRepository {
    /// Creates a new DecisionRepository.
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// Creates or replaces a decision.
    ///
    /// # Errors
    /// Returns an error if the query fails, or if the strategy does not exist.
    pub async fn save(
        &self,
        id: Uuid,
        strategy_id: Uuid,
        last_at: DateTime<Utc>,
        decision: &serde_json::Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO strategy_decisions (id, strategy_id, last_at, decision) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (id) DO UPDATE SET last_at = EXCLUDED.last_at, \
                                            decision = EXCLUDED.decision",
        )
        .bind(id)
        .bind(strategy_id)
        .bind(last_at)
        .bind(decision)
        .execute(self.pool.as_ref())
        .await?;
        sqlx::query(
            "DELETE FROM strategy_decisions \
             WHERE strategy_id = $1 AND last_at < NOW() - INTERVAL '90 days'",
        )
        .bind(strategy_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Returns the last decisions of a strategy, newest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_recent(
        &self,
        strategy_id: Uuid,
        limit: u32,
    ) -> Result<Vec<serde_json::Value>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT decision FROM strategy_decisions WHERE strategy_id = $1 \
             ORDER BY last_at DESC, id LIMIT $2",
        )
        .bind(strategy_id)
        .bind(i64::from(limit))
        .fetch_all(self.pool.as_ref())
        .await
    }
}
