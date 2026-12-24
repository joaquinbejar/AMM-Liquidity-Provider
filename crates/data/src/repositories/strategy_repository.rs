//! Strategy repository.

use sqlx::{FromRow, PgPool};
use std::sync::Arc;
use uuid::Uuid;

/// Columns of a [`StrategyRecord`].
const COLUMNS: &str = "id, name, description, strategy_type, pool_address, config, is_active, \
                       created_at, updated_at";

/// Database record of a strategy.
#[derive(Debug, Clone, FromRow)]
pub struct StrategyRecord {
    /// Unique identifier.
    pub id: Uuid,
    /// Name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Strategy type.
    pub strategy_type: String,
    /// Address of the pool it manages.
    pub pool_address: String,
    /// Rest of the configuration.
    pub config: serde_json::Value,
    /// Whether it must be running.
    pub is_active: bool,
    /// Creation time.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Time of the last change.
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// Repository for strategy CRUD operations.
#[derive(Clone)]
pub struct StrategyRepository {
    pool: Arc<PgPool>,
}

impl StrategyRepository {
    /// Creates a new StrategyRepository.
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// Returns every strategy, oldest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find_all(&self) -> Result<Vec<StrategyRecord>, sqlx::Error> {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM strategies ORDER BY created_at, id"
        )))
        .fetch_all(self.pool.as_ref())
        .await
    }

    /// Finds a strategy.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn find(&self, id: Uuid) -> Result<Option<StrategyRecord>, sqlx::Error> {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM strategies WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await
    }

    /// Inserts a strategy.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn insert(&self, record: &StrategyRecord) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO strategies (id, name, description, strategy_type, pool_address, config,
                                    is_active, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            "#,
        )
        .bind(record.id)
        .bind(&record.name)
        .bind(&record.description)
        .bind(&record.strategy_type)
        .bind(&record.pool_address)
        .bind(&record.config)
        .bind(record.is_active)
        .bind(record.created_at)
        .bind(record.updated_at)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Replaces the configuration of a strategy. It keeps running, or stopped.
    ///
    /// Returns `false` if it does not exist.
    ///
    /// # Errors
    /// Returns an error if the query fails, or if it is active and another
    /// active strategy manages the new pool.
    pub async fn update(&self, record: &StrategyRecord) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            r#"
            UPDATE strategies
            SET name = $2, description = $3, strategy_type = $4, pool_address = $5, config = $6,
                updated_at = $7
            WHERE id = $1
            "#,
        )
        .bind(record.id)
        .bind(&record.name)
        .bind(&record.description)
        .bind(&record.strategy_type)
        .bind(&record.pool_address)
        .bind(&record.config)
        .bind(record.updated_at)
        .execute(self.pool.as_ref())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Marks a strategy as active or not.
    ///
    /// Returns `false` if it does not exist or was already like that.
    ///
    /// # Errors
    /// Returns an error if the query fails, or if another active strategy
    /// manages the same pool.
    pub async fn set_active(&self, id: Uuid, active: bool) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE strategies SET is_active = $2, updated_at = NOW() \
             WHERE id = $1 AND is_active <> $2",
        )
        .bind(id)
        .bind(active)
        .execute(self.pool.as_ref())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Deletes a strategy. Returns `false` if it does not exist.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn delete(&self, id: Uuid) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("DELETE FROM strategies WHERE id = $1")
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
