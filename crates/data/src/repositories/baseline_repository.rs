//! Repository of PnL baselines.

use sqlx::PgPool;
use std::sync::Arc;

/// Stores where the PnL of each position starts, as opaque JSON.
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
