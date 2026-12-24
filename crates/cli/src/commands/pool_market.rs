//! Real conditions of a pool: fees and liquidity from the chain, and hourly
//! price and volume from GeckoTerminal.

use anyhow::{Context, Result, bail};
use clmm_lp_data::prelude::*;
use clmm_lp_domain::prelude::*;
use clmm_lp_protocols::prelude::*;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds of each step.
pub const HOUR: u64 = 3600;

/// Hours in a year.
const HOURS_PER_YEAR: f64 = 365.0 * 24.0;

/// Conditions of an Orca pool. Amounts are in token B.
pub struct PoolMarket {
    /// Pool address.
    pub pool: String,
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// Current price.
    pub price: Decimal,
    /// Fee rate.
    pub fee_rate: FeeRate,
    /// Part of the fees that the protocol keeps.
    pub protocol_fee: Decimal,
    /// Current active liquidity.
    pub liquidity: ConstantLiquidity,
    /// Hourly prices, oldest first.
    pub prices: Vec<Price>,
    /// Hourly volumes, for the same hours as the prices.
    pub volumes: Vec<Decimal>,
}

impl PoolMarket {
    /// Reads the pool and its history.
    pub async fn load(pool: &str, days: u64) -> Result<Self> {
        let mut rpc = RpcConfig::default();
        if let Ok(url) = std::env::var("SOLANA_RPC_URL") {
            rpc = RpcConfig::new(url);
        }
        let reader = WhirlpoolReader::new(Arc::new(RpcProvider::new(rpc)));
        let state = reader
            .get_pool_state(pool)
            .await
            .with_context(|| format!("Cannot read the Orca pool {pool}"))?;
        let (decimals_a, decimals_b) = reader.get_decimals(&state).await?;
        let price = state.price_with_decimals(decimals_a, decimals_b);

        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let history = GeckoTerminalProvider::new()
            .get_pool_history(
                pool,
                &state.token_mint_a.to_string(),
                now.saturating_sub(days * 24 * HOUR),
                now,
            )
            .await
            .context("Cannot get the history of the pool")?;
        let candles = history.candles;
        if candles.len() < 2 {
            bail!("The pool does not have enough history");
        }

        Ok(Self {
            pool: pool.to_string(),
            symbol_a: history.symbol_a,
            symbol_b: history.symbol_b,
            price,
            fee_rate: FeeRate::from_decimal(state.fee_rate()).context("Invalid fee rate")?,
            protocol_fee: Decimal::from(state.protocol_fee_rate_bps) / Decimal::from(10_000),
            liquidity: ConstantLiquidity::from_raw(state.liquidity, decimals_a, decimals_b)
                .context("Invalid pool liquidity")?,
            prices: candles.iter().map(|c| Price::new(c.close)).collect(),
            volumes: candles.iter().map(|c| c.volume_b).collect(),
        })
    }

    /// Creates the configuration of a simulation in this pool.
    pub fn config(&self, capital: Decimal, range: PriceRange, costs: Costs) -> SimulationConfig {
        SimulationConfig::new(capital, range)
            .with_fee_rate(self.fee_rate)
            .with_protocol_fee(self.protocol_fee)
            .with_rebalance_cost(costs.transaction)
            .with_slippage(costs.slippage)
            .with_step_duration(HOUR)
    }

    /// Returns the mean volume per hour.
    pub fn mean_volume(&self) -> Decimal {
        self.volumes.iter().sum::<Decimal>() / Decimal::from(self.volumes.len())
    }

    /// Returns the annual volatility of the hourly returns.
    pub fn volatility(&self) -> Result<f64> {
        let prices: Option<Vec<f64>> = self.prices.iter().map(|p| p.value.to_f64()).collect();
        Ok(annual_volatility(
            &prices.context("Invalid price")?,
            HOURS_PER_YEAR,
        ))
    }

    /// Explains what the simulations take for granted.
    pub fn assumptions(&self, costs: Costs) -> Vec<String> {
        vec![
            format!(
                "The active liquidity of the pool is always the current one ({:.0}). \
                 There is no public history of it.",
                self.liquidity.0
            ),
            format!(
                "The fee is always {}%, and the protocol keeps {}% of it.",
                (self.fee_rate.as_decimal() * Decimal::ONE_HUNDRED).normalize(),
                (self.protocol_fee * Decimal::ONE_HUNDRED).normalize()
            ),
            "An hour earns fees if its last price is in range.".to_string(),
            format!(
                "Each rebalance costs {} {} plus the pool fee and {}% of slippage on the swap. \
                 The entry has no cost.",
                costs.transaction,
                self.symbol_b,
                (costs.slippage * Decimal::ONE_HUNDRED).normalize()
            ),
            "Fees are not reinvested, and pool rewards are not included.".to_string(),
        ]
    }
}

/// Costs of changing a position.
#[derive(Debug, Clone, Copy, clap::Args)]
pub struct Costs {
    /// Transaction cost of each rebalance, in token B
    #[arg(long = "tx-cost", default_value = "0.1")]
    pub transaction: Decimal,

    /// Slippage of the rebalance swaps (0.001 is 0.1%)
    #[arg(long, default_value = "0.001")]
    pub slippage: Decimal,
}

/// Annual volatility of the logarithmic returns of a price series.
pub fn annual_volatility(prices: &[f64], periods_per_year: f64) -> f64 {
    let returns: Vec<f64> = prices.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
    if returns.len() < 2 {
        return 0.0;
    }
    let mean = returns.iter().sum::<f64>() / returns.len() as f64;
    let variance =
        returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (returns.len() - 1) as f64;
    (variance * periods_per_year).sqrt()
}

/// Converts a volatility to a decimal for the reports.
pub fn to_decimal(value: f64) -> Result<Decimal> {
    Decimal::from_f64(value).context("Invalid number")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volatility_is_annualized() {
        // Returns of +1% and -1%: deviation of 1% * sqrt(4/3)
        let up = 0.01_f64.exp();
        let prices = [1.0, up, 1.0, up, 1.0];
        let expected = 0.01 * (4.0_f64 / 3.0).sqrt() * 8760.0_f64.sqrt();
        assert!((annual_volatility(&prices, 8760.0) - expected).abs() < 1e-9);
        assert_eq!(annual_volatility(&[1.0, 2.0], 8760.0), 0.0);
    }
}
