//! Repository of operations.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sqlx::{FromRow, PgPool};
use std::sync::Arc;
use uuid::Uuid;

/// Database record of an operation.
#[derive(Debug, Clone, FromRow)]
pub struct OperationRecord {
    /// Identifier.
    pub id: Uuid,
    /// Kind of operation.
    pub kind: String,
    /// Status. Only one per position can be `running`.
    pub status: String,
    /// Pool.
    pub pool_address: String,
    /// Position that is changed.
    pub position_address: Option<String>,
    /// Position that is opened.
    pub new_position_address: Option<String>,
    /// Fees paid, in lamports.
    pub fee_lamports: i64,
    /// Number of changes.
    pub version: i64,
    /// Everything else.
    pub state: serde_json::Value,
    /// Creation time.
    pub created_at: DateTime<Utc>,
    /// Time of the last change.
    pub updated_at: DateTime<Utc>,
}

/// Stores operations. Their state is opaque JSON.
#[derive(Clone)]
pub struct OperationRepository {
    pool: Arc<PgPool>,
}

impl OperationRepository {
    /// Creates a new OperationRepository.
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// Inserts an operation. Returns `false` if it exists, or if its position has
    /// another one running.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn insert(&self, record: &OperationRecord) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            r#"
            INSERT INTO operations (id, kind, status, pool_address, position_address,
                                    new_position_address, fee_lamports, version, state,
                                    created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(record.id)
        .bind(&record.kind)
        .bind(&record.status)
        .bind(&record.pool_address)
        .bind(&record.position_address)
        .bind(&record.new_position_address)
        .bind(record.fee_lamports)
        .bind(record.version)
        .bind(&record.state)
        .bind(record.created_at)
        .bind(record.updated_at)
        .execute(self.pool.as_ref())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Saves the next version of an operation. Returns `false` if the stored one is
    /// not the previous version.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn update(&self, record: &OperationRecord) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            r#"
            UPDATE operations
            SET status = $2, new_position_address = $3, fee_lamports = $4, version = $5,
                state = $6, updated_at = $7, kind = $8, position_address = $9
            WHERE id = $1 AND version = $5 - 1
            "#,
        )
        .bind(record.id)
        .bind(&record.status)
        .bind(&record.new_position_address)
        .bind(record.fee_lamports)
        .bind(record.version)
        .bind(&record.state)
        .bind(record.updated_at)
        // A rebalance can end as a close, maybe of the position that it opened
        .bind(&record.kind)
        .bind(&record.position_address)
        .execute(self.pool.as_ref())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Finds the state of an operation.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find(&self, id: Uuid) -> Result<Option<serde_json::Value>, sqlx::Error> {
        sqlx::query_scalar("SELECT state FROM operations WHERE id = $1")
            .bind(id)
            .fetch_optional(self.pool.as_ref())
            .await
    }

    /// Returns the state of the last operations, newest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_recent(&self, limit: u32) -> Result<Vec<serde_json::Value>, sqlx::Error> {
        sqlx::query_scalar("SELECT state FROM operations ORDER BY created_at DESC, id LIMIT $1")
            .bind(i64::from(limit))
            .fetch_all(self.pool.as_ref())
            .await
    }

    /// Returns the state of the operations that are not finished, oldest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_running(&self) -> Result<Vec<serde_json::Value>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT state FROM operations WHERE status = 'running' ORDER BY created_at, id",
        )
        .fetch_all(self.pool.as_ref())
        .await
    }

    /// Returns when a rebalance opened a position, if one did.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn rebalanced_at(
        &self,
        position_address: &str,
    ) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT updated_at FROM operations \
             WHERE new_position_address = $1 AND kind = 'rebalance' AND status = 'done'",
        )
        .bind(position_address)
        .fetch_optional(self.pool.as_ref())
        .await
    }

    /// Returns the rebalances done in a pool, and the lamports and USD that all of its
    /// operations cost.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn totals(&self, pool_address: &str) -> Result<(i64, i64, Decimal), sqlx::Error> {
        sqlx::query_as(
            "SELECT COUNT(*) FILTER (WHERE kind = 'rebalance' AND status = 'done'), \
                    COALESCE(SUM(fee_lamports), 0)::BIGINT, \
                    COALESCE(SUM((state->>'cost_usd')::NUMERIC), 0) \
             FROM operations WHERE pool_address = $1",
        )
        .bind(pool_address)
        .fetch_one(self.pool.as_ref())
        .await
    }
}
