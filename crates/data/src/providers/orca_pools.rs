//! Orca API provider: the most traded pools and their statistics.

use anyhow::{Context, Result};
use reqwest::{Client, StatusCode};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

const API_URL: &str = "https://api.orca.so/v2/solana";

/// Pools allowed per request.
const MAX_POOLS: u32 = 100;

/// Token of a pool.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OrcaToken {
    /// Mint address.
    pub address: String,
    /// Symbol.
    pub symbol: String,
    /// Decimals.
    pub decimals: u8,
}

/// Statistics of a period.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct OrcaPoolStats {
    /// Volume in USD.
    pub volume: Option<Decimal>,
    /// Fees in USD.
    pub fees: Option<Decimal>,
}

/// Statistics by period.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct OrcaPoolPeriods {
    /// Last 24 hours.
    #[serde(default, rename = "24h")]
    pub day: OrcaPoolStats,
}

/// Whirlpool, as described by the Orca API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrcaPool {
    /// Pool address.
    pub address: String,
    /// Token A.
    pub token_a: OrcaToken,
    /// Token B.
    pub token_b: OrcaToken,
    /// Tick spacing.
    pub tick_spacing: u16,
    /// Fee rate in millionths (400 is 0.04%).
    pub fee_rate: u32,
    /// Current tick.
    pub tick_current_index: i32,
    /// Active liquidity.
    pub liquidity: String,
    /// Price of token A in token B.
    pub price: Decimal,
    /// Total value locked in USD.
    pub tvl_usdc: Option<Decimal>,
    /// Statistics.
    #[serde(default)]
    pub stats: OrcaPoolPeriods,
}

impl OrcaPool {
    /// Fees of the last day in a year over the TVL, as a fraction. It is what the
    /// whole pool earned, not what a concentrated position would earn.
    #[must_use]
    pub fn fee_apr(&self) -> Option<Decimal> {
        self.stats
            .day
            .fees?
            .checked_div(self.tvl_usdc?)?
            .checked_mul(Decimal::from(365))
    }
}

#[derive(Deserialize)]
struct Response<T> {
    data: T,
}

/// Provider for the Orca API.
pub struct OrcaPoolsProvider {
    client: Client,
    base_url: String,
}

impl Default for OrcaPoolsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OrcaPoolsProvider {
    /// Creates a new provider.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: Client::new(),
            base_url: API_URL.to_string(),
        }
    }

    /// Sets a custom base URL (useful for testing).
    #[must_use]
    pub fn with_base_url(mut self, url: String) -> Self {
        self.base_url = url;
        self
    }

    /// Fetches the pools with the most volume in the last 24 hours.
    ///
    /// # Errors
    /// Returns an error if the request fails.
    pub async fn top_pools(&self, count: u32) -> Result<Vec<OrcaPool>> {
        let size = count.clamp(1, MAX_POOLS);
        self.get(&format!(
            "/pools?size={size}&sortBy=volume24h&sortDirection=desc"
        ))
        .await?
        .context("Orca has no pools")
    }

    /// Fetches a pool, or `None` if Orca does not know it.
    ///
    /// # Errors
    /// Returns an error if the request fails.
    pub async fn pool(&self, address: &str) -> Result<Option<OrcaPool>> {
        self.get(&format!("/pools/{address}")).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>> {
        let response = self
            .client
            .get(format!("{}{path}", self.base_url))
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response: Response<T> = response.error_for_status()?.json().await?;
        Ok(Some(response.data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_pool() {
        let body = r#"{"data": [{
            "address": "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
            "tickSpacing": 4, "feeRate": 400, "liquidity": "365740883869851",
            "tickCurrentIndex": -28155, "price": "59.88701352137024339000",
            "tokenA": {"address": "So1", "symbol": "SOL", "decimals": 9, "tags": []},
            "tokenB": {"address": "EPj", "symbol": "USDC", "decimals": 6, "tags": []},
            "tvlUsdc": "1000000", "stats": {"24h": {"volume": "60630456.88", "fees": "1000",
            "rewards": null}, "7d": {"volume": null}}
        }], "meta": {}}"#;

        let pools: Response<Vec<OrcaPool>> = serde_json::from_str(body).unwrap();
        let pool = &pools.data[0];

        assert_eq!(pool.token_a.symbol, "SOL");
        assert_eq!(pool.price.round_dp(2).to_string(), "59.89");
        assert_eq!(pool.fee_apr(), Some(Decimal::new(365, 3)));
    }
}
