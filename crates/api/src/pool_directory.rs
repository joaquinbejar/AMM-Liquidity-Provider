//! Statistics of the pools, kept for a while to respect the limits of the API.

use crate::error::ApiError;
use clmm_lp_data::prelude::{OrcaPool, OrcaPoolsProvider};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tracing::warn;

/// Time that the list is valid.
const TTL: Duration = Duration::from_secs(60);

/// Pools in the list.
const COUNT: u32 = 100;

/// List of pools with a cache.
#[derive(Default)]
pub struct PoolDirectory {
    provider: OrcaPoolsProvider,
    top: Mutex<Option<(Instant, Vec<OrcaPool>)>>,
}

impl PoolDirectory {
    /// Creates a directory with its own provider.
    #[must_use]
    pub fn new(provider: OrcaPoolsProvider) -> Self {
        Self {
            provider,
            top: Mutex::default(),
        }
    }

    /// Returns the pools with the most volume. If they cannot be updated, it
    /// returns the last known ones.
    ///
    /// # Errors
    /// Returns an error if there has never been an answer.
    pub async fn top(&self) -> Result<Vec<OrcaPool>, ApiError> {
        // Requests that arrive together wait for the first one, and share its answer
        let mut top = self.top.lock().await;
        if let Some((updated, pools)) = top.as_ref()
            && updated.elapsed() < TTL
        {
            return Ok(pools.clone());
        }
        match (self.provider.top_pools(COUNT).await, top.as_mut()) {
            (Ok(pools), _) => {
                *top = Some((Instant::now(), pools.clone()));
                Ok(pools)
            }
            (Err(e), Some((updated, pools))) => {
                warn!(error = %e, "Cannot update the pools, using the last ones");
                *updated = Instant::now();
                Ok(pools.clone())
            }
            (Err(e), None) => {
                warn!(error = %e, "Cannot get the pools");
                Err(ApiError::ServiceUnavailable(
                    "The pool data is not available".to_string(),
                ))
            }
        }
    }

    /// Finds a pool, in the list or asking for it.
    ///
    /// # Errors
    /// Returns an error if the request fails.
    pub async fn find(&self, address: &str) -> anyhow::Result<Option<OrcaPool>> {
        if let Some((updated, pools)) = self.top.lock().await.as_ref()
            && updated.elapsed() < TTL
            && let Some(pool) = pools.iter().find(|p| p.address == address)
        {
            return Ok(Some(pool.clone()));
        }
        self.provider.pool(address).await
    }
}
