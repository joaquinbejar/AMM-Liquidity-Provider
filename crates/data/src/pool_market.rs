//! Real conditions of a pool: fees and liquidity from the chain, and hourly
//! price and volume from GeckoTerminal.

use crate::providers::{GeckoTerminalProvider, PoolCandle};
use anyhow::{Context, Result, bail};
use clmm_lp_domain::prelude::{FeeRate, Price, PriceRange};
use clmm_lp_protocols::prelude::{WhirlpoolReader, tick_to_price};
use clmm_lp_simulation::prelude::{ConstantLiquidity, HistoricalVolume, SimulationConfig};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, MathematicalOps};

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
    /// Decimals of the tokens A and B.
    pub decimals: (u8, u8),
    /// Hourly prices and volumes, oldest first. At least two.
    pub candles: Vec<PoolCandle>,
}

impl PoolMarket {
    /// Reads the pool and its history between two Unix timestamps.
    ///
    /// # Errors
    /// Returns an error if the pool cannot be read or has not enough history.
    pub async fn load(
        reader: &WhirlpoolReader,
        history: &GeckoTerminalProvider,
        pool: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Self> {
        let state = reader
            .get_pool_state(pool)
            .await
            .with_context(|| format!("Cannot read the Orca pool {pool}"))?;
        let (decimals_a, decimals_b) = reader.get_decimals(&state).await?;

        let history = history
            .get_pool_history(pool, &state.token_mint_a.to_string(), start_time, end_time)
            .await
            .context("Cannot get the history of the pool")?;
        if history.candles.len() < 2 {
            bail!("The pool does not have enough history");
        }

        Ok(Self {
            pool: pool.to_string(),
            symbol_a: history.symbol_a,
            symbol_b: history.symbol_b,
            price: state.price_with_decimals(decimals_a, decimals_b),
            fee_rate: FeeRate::from_decimal(state.fee_rate()).context("Invalid fee rate")?,
            protocol_fee: Decimal::from(state.protocol_fee_rate_bps) / Decimal::from(10_000),
            liquidity: ConstantLiquidity::from_raw(state.liquidity, decimals_a, decimals_b)
                .context("Invalid pool liquidity")?,
            decimals: (decimals_a, decimals_b),
            candles: history.candles,
        })
    }

    /// Returns the hourly prices.
    #[must_use]
    pub fn prices(&self) -> Vec<Price> {
        self.candles.iter().map(|c| Price::new(c.close)).collect()
    }

    /// Returns the hourly volumes.
    #[must_use]
    pub fn volume(&self) -> HistoricalVolume {
        HistoricalVolume(self.candles.iter().map(|c| c.volume_b).collect())
    }

    /// Returns the prices of a tick range, or `None` if they do not fit in a `Decimal`.
    #[must_use]
    pub fn tick_range(&self, tick_lower: i32, tick_upper: i32) -> Option<PriceRange> {
        let scale =
            Decimal::TEN.checked_powi(i64::from(self.decimals.0) - i64::from(self.decimals.1))?;
        let price = |tick| tick_to_price(tick).checked_mul(scale).map(Price::new);
        Some(PriceRange::new(price(tick_lower)?, price(tick_upper)?))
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
        self.candles.iter().map(|c| c.volume_b).sum::<Decimal>() / Decimal::from(self.candles.len())
    }

    /// Returns the annual volatility of the hourly returns.
    pub fn volatility(&self) -> Result<f64> {
        let prices: Option<Vec<f64>> = self.candles.iter().map(|c| c.close.to_f64()).collect();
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
#[derive(Debug, Clone, Copy)]
pub struct Costs {
    /// Transaction cost of each rebalance, in token B
    pub transaction: Decimal,

    /// Slippage of the rebalance swaps (0.001 is 0.1%)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_converted_with_the_token_decimals() {
        let market = PoolMarket {
            pool: String::new(),
            symbol_a: "SOL".to_string(),
            symbol_b: "USDC".to_string(),
            price: Decimal::from(60),
            fee_rate: FeeRate::from_decimal(Decimal::new(4, 4)).unwrap(),
            protocol_fee: Decimal::ZERO,
            liquidity: ConstantLiquidity(Decimal::ONE),
            decimals: (9, 6),
            candles: vec![],
        };

        // Real tick and price of the SOL/USDC pool
        let range = market.tick_range(-28155, 0).unwrap();

        assert_eq!(range.lower_price.value.round_dp(1), Decimal::new(599, 1));
        assert_eq!(range.upper_price.value, Decimal::from(1000));
    }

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
