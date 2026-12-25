//! Database connection wrapper and migration runner.
//!
//! Provides a unified interface for database operations including
//! connection management, repository access, and schema migrations.

use super::{
    BaselineRepository, DecisionRepository, LiquidityRepository, OperationRepository,
    PoolRepository, PriceRepository, SimulationRepository, StrategyRepository,
};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use std::time::Duration;

/// Database connection wrapper for repositories.
///
/// Manages the PostgreSQL connection pool and provides factory methods
/// for creating repository instances.
#[derive(Clone)]
pub struct Database {
    pool: Arc<PgPool>,
}

impl Database {
    /// Creates a new Database wrapper from a connection pool.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool: Arc::new(pool),
        }
    }

    /// Creates a new database connection from a connection string.
    ///
    /// # Arguments
    /// * `database_url` - PostgreSQL connection string in the format:
    ///   `postgres://user:password@host:port/database`
    ///
    /// # Errors
    /// Returns an error if the connection fails.
    ///
    /// # Examples
    /// ```ignore
    /// let db = Database::connect("postgres://user:pass@localhost/mydb").await?;
    /// ```
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        Self::connect_with(database_url, 10).await
    }

    /// Creates a new database connection with a maximum number of connections.
    ///
    /// # Errors
    /// Returns an error if the connection fails.
    pub async fn connect_with(
        database_url: &str,
        max_connections: u32,
    ) -> Result<Self, sqlx::Error> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(database_url)
            .await?;
        Ok(Self::new(pool))
    }

    /// Returns a reference to the connection pool.
    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Creates a PoolRepository instance.
    #[must_use]
    pub fn pools(&self) -> PoolRepository {
        PoolRepository::new(self.pool.clone())
    }

    /// Creates a SimulationRepository instance.
    #[must_use]
    pub fn simulations(&self) -> SimulationRepository {
        SimulationRepository::new(self.pool.clone())
    }

    /// Creates a PriceRepository instance.
    #[must_use]
    pub fn prices(&self) -> PriceRepository {
        PriceRepository::new(self.pool.clone())
    }

    /// Creates a StrategyRepository instance.
    #[must_use]
    pub fn strategies(&self) -> StrategyRepository {
        StrategyRepository::new(self.pool.clone())
    }

    /// Creates a BaselineRepository instance.
    #[must_use]
    pub fn baselines(&self) -> BaselineRepository {
        BaselineRepository::new(self.pool.clone())
    }

    /// Creates an OperationRepository instance.
    #[must_use]
    pub fn operations(&self) -> OperationRepository {
        OperationRepository::new(self.pool.clone())
    }

    /// Creates a DecisionRepository instance.
    #[must_use]
    pub fn decisions(&self) -> DecisionRepository {
        DecisionRepository::new(self.pool.clone())
    }

    /// Creates a LiquidityRepository instance.
    #[must_use]
    pub fn liquidity(&self) -> LiquidityRepository {
        LiquidityRepository::new(self.pool.clone())
    }

    /// Checks that the database answers.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub async fn ping(&self) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT 1").execute(self.pool()).await?;
        Ok(())
    }

    /// Applies the pending migrations, in order.
    ///
    /// Databases created before migrations were recorded are fine: the first
    /// ones only create what is missing.
    ///
    /// # Errors
    /// Returns an error if a migration fails, or if an applied one was edited.
    pub async fn migrate(&self) -> Result<(), sqlx::migrate::MigrateError> {
        sqlx::migrate!("./migrations").run(self.pool()).await
    }
}
