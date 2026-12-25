//! Repository of the PnL of the positions.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::sync::Arc;

/// Stores where the PnL of each position starts, and the results of the ones that are
/// over, as opaque JSON.
#[derive(Clone)]
pub struct BaselineRepository {
    pool: Arc<PgPool>,
}

impl BaselineRepository {
    /// Creates a new BaselineRepository.
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// Returns every baseline with the address of its position.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_all(&self) -> Result<Vec<(String, serde_json::Value)>, sqlx::Error> {
        sqlx::query_as("SELECT position_address, baseline FROM position_baselines")
            .fetch_all(self.pool.as_ref())
            .await
    }

    /// Creates or replaces the baseline of a position.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn save(
        &self,
        position_address: &str,
        baseline: &serde_json::Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO position_baselines (position_address, baseline)
            VALUES ($1, $2)
            ON CONFLICT (position_address) DO UPDATE SET
                baseline = EXCLUDED.baseline,
                updated_at = NOW()
            "#,
        )
        .bind(position_address)
        .bind(baseline)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Adds the result of a position between two moments. If there is already one with
    /// the same start, nothing changes.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn insert_result(
        &self,
        position_address: &str,
        pool_address: &str,
        (since, until): (DateTime<Utc>, DateTime<Utc>),
        result: &serde_json::Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO position_results (position_address, pool_address, since, until, result) \
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
        )
        .bind(position_address)
        .bind(pool_address)
        .bind(since)
        .bind(until)
        .bind(result)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Returns the results of a pool, newest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_results(
        &self,
        pool_address: &str,
    ) -> Result<Vec<serde_json::Value>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT result FROM position_results WHERE pool_address = $1 ORDER BY until DESC",
        )
        .bind(pool_address)
        .fetch_all(self.pool.as_ref())
        .await
    }

    /// Deletes the baseline of a position.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn delete(&self, position_address: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM position_baselines WHERE position_address = $1")
            .bind(position_address)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}
