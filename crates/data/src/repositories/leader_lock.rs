//! Lock that only one process can hold.

use super::Database;
use sqlx::{Connection, PgConnection};
use std::time::Duration;

/// Key of the lock. Any constant works, as long as nothing else uses it.
const LOCK_KEY: i64 = 0x434c_4d4d_4c50;

/// Time to wait for the database before giving the lock up for lost.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Held by the only replica that may execute strategies.
///
/// It is a session lock: PostgreSQL releases it when the connection ends, so a
/// dead replica never blocks the rest.
pub struct LeaderLock {
    connection: PgConnection,
}

impl LeaderLock {
    /// Takes the lock, or returns `None` if another process holds it.
    ///
    /// # Errors
    /// Returns an error if the database fails.
    pub async fn try_acquire(database: &Database) -> Result<Option<Self>, sqlx::Error> {
        // Out of the pool, so nobody else uses or recycles the session
        let mut connection = database.pool().acquire().await?.detach();
        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(LOCK_KEY)
            .fetch_one(&mut connection)
            .await?;
        if !acquired {
            connection.close().await?;
            return Ok(None);
        }
        Ok(Some(Self { connection }))
    }

    /// Checks that the session, and so the lock, is still alive.
    pub async fn is_held(&mut self) -> bool {
        let check = sqlx::query("SELECT 1").execute(&mut self.connection);
        matches!(tokio::time::timeout(CHECK_TIMEOUT, check).await, Ok(Ok(_)))
    }

    /// Releases the lock.
    ///
    /// # Errors
    /// Returns an error if the connection cannot be closed cleanly.
    pub async fn release(self) -> Result<(), sqlx::Error> {
        self.connection.close().await
    }
}
