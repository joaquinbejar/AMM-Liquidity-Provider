//! Repository of the active liquidity of the pools.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::sync::Arc;

/// Stores the raw active liquidity of the pools, once per hour.
#[derive(Clone)]
pub struct LiquidityRepository {
    pool: Arc<PgPool>,
}

impl LiquidityRepository {
    /// Creates a new LiquidityRepository.
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// Saves the liquidity of a pool at a moment. Only the first one of each hour is
    /// kept.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn insert(
        &self,
        pool_address: &str,
        time: DateTime<Utc>,
        liquidity: u128,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO pool_liquidity (pool_address, hour, liquidity) \
             VALUES ($1, date_trunc('hour', $2, 'UTC'), $3::TEXT::NUMERIC) \
             ON CONFLICT DO NOTHING",
        )
        .bind(pool_address)
        .bind(time)
        // It does not fit in the numeric types of Rust
        .bind(liquidity.to_string())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Returns the liquidity of a pool between two moments, oldest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find(
        &self,
        pool_address: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<(DateTime<Utc>, u128)>, sqlx::Error> {
        let rows: Vec<(DateTime<Utc>, String)> = sqlx::query_as(
            "SELECT hour, liquidity::TEXT FROM pool_liquidity \
             WHERE pool_address = $1 AND hour BETWEEN $2 AND $3 ORDER BY hour",
        )
        .bind(pool_address)
        .bind(start)
        .bind(end)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter()
            .map(|(hour, liquidity)| {
                let liquidity = liquidity.parse();
                Ok((
                    hour,
                    liquidity.map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
                ))
            })
            .collect()
    }
}
