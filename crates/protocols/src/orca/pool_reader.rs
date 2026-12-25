//! Orca Whirlpool pool reader.
//!
//! Reads pool state from on-chain accounts.

use super::account::decode_whirlpool;
use super::position_reader::mint_decimals;
use crate::rpc::RpcProvider;
use anyhow::{Context, Result, bail};
use orca_whirlpools_client::{Whirlpool, WhirlpoolRewardInfo};
use orca_whirlpools_core::{
    FEE_RATE_DENOMINATOR, MAX_TICK_INDEX, MIN_TICK_INDEX, get_full_range_tick_indexes,
    is_full_range_only, sqrt_price_to_price, tick_index_to_price,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use solana_sdk::account::Account;
use solana_sdk::pubkey::Pubkey;
use std::str::FromStr;
use std::sync::Arc;
use tracing::{debug, info};

/// Orca Whirlpool program ID.
pub const WHIRLPOOL_PROGRAM_ID: &str = "whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc";

/// Reads Orca Whirlpool pool state from on-chain.
pub struct WhirlpoolReader {
    /// RPC provider.
    provider: Arc<RpcProvider>,
}

impl WhirlpoolReader {
    /// Creates a new Whirlpool reader.
    pub fn new(provider: Arc<RpcProvider>) -> Self {
        Self { provider }
    }

    /// Gets the pool state for a given pool address.
    ///
    /// # Errors
    /// Returns an error if the account cannot be read or is not a Whirlpool.
    pub async fn get_pool_state(&self, pool_address: &str) -> Result<WhirlpoolState> {
        let pubkey = Pubkey::from_str(pool_address).context("Invalid pool address")?;

        info!(pool = pool_address, "Fetching Whirlpool state");

        let account = self.provider.get_account(&pubkey).await?;
        let state = WhirlpoolState::from_account(&account, pool_address)?;

        debug!(
            tick = state.tick_current,
            liquidity = %state.liquidity,
            "Parsed Whirlpool state"
        );

        Ok(state)
    }

    /// Gets the decimals of the tokens A and B of a pool.
    ///
    /// # Errors
    /// Returns an error if the mint accounts cannot be read.
    pub async fn get_decimals(&self, pool: &WhirlpoolState) -> Result<(u8, u8)> {
        let accounts = self
            .provider
            .get_multiple_accounts(&[pool.token_mint_a, pool.token_mint_b])
            .await?;
        match accounts.as_slice() {
            [Some(a), Some(b)] => Ok((mint_decimals(a)?, mint_decimals(b)?)),
            _ => bail!("Token mint not found"),
        }
    }

    /// Gets the current price from a pool, without adjusting for token decimals.
    pub async fn get_current_price(&self, pool_address: &str) -> Result<Decimal> {
        let state = self.get_pool_state(pool_address).await?;
        Ok(state.price)
    }

    /// Gets the current tick from a pool.
    pub async fn get_current_tick(&self, pool_address: &str) -> Result<i32> {
        let state = self.get_pool_state(pool_address).await?;
        Ok(state.tick_current)
    }

    /// Gets the liquidity at the current tick.
    pub async fn get_liquidity(&self, pool_address: &str) -> Result<u128> {
        let state = self.get_pool_state(pool_address).await?;
        Ok(state.liquidity)
    }

    /// Gets multiple pool states in a single batch, in the order of `addresses`.
    ///
    /// # Errors
    /// Returns an error if any address is invalid, missing or not a Whirlpool.
    pub async fn get_multiple_pools(&self, addresses: &[&str]) -> Result<Vec<WhirlpoolState>> {
        let pubkeys = addresses
            .iter()
            .map(|a| Pubkey::from_str(a).with_context(|| format!("Invalid pool address: {a}")))
            .collect::<Result<Vec<_>>>()?;

        let accounts = self.provider.get_multiple_accounts(&pubkeys).await?;

        addresses
            .iter()
            .zip(accounts)
            .map(|(address, account)| {
                let account = account.with_context(|| format!("Pool not found: {address}"))?;
                WhirlpoolState::from_account(&account, address)
                    .with_context(|| format!("Invalid pool: {address}"))
            })
            .collect()
    }
}

/// Tokens that a pool gives to its liquidity, besides the fees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolReward {
    /// Mint of the token.
    pub mint: Pubkey,
    /// Tokens per second in their smallest unit (Q64.64), shared by the liquidity in
    /// range.
    pub emissions_per_second: u128,
}

/// Parsed Whirlpool state.
#[derive(Debug, Clone)]
pub struct WhirlpoolState {
    /// Pool address.
    pub address: String,
    /// Token A mint.
    pub token_mint_a: Pubkey,
    /// Token B mint.
    pub token_mint_b: Pubkey,
    /// Current tick index.
    pub tick_current: i32,
    /// Tick spacing.
    pub tick_spacing: u16,
    /// Current sqrt price (Q64.64).
    pub sqrt_price: u128,
    /// Current price, without adjusting for token decimals.
    pub price: Decimal,
    /// Current liquidity.
    pub liquidity: u128,
    /// Fee rate in millionths (400 is 0.04%), as stored on-chain.
    pub fee_rate_millionths: u16,
    /// Share of the fees kept by the protocol, in basis points.
    pub protocol_fee_rate_bps: u16,
    /// Fee growth global for token A.
    pub fee_growth_global_a: u128,
    /// Fee growth global for token B.
    pub fee_growth_global_b: u128,
    /// Rewards of the pool.
    pub rewards: Vec<PoolReward>,
}

impl WhirlpoolState {
    /// Decodes a pool account.
    ///
    /// # Errors
    /// Returns an error if the account is not a Whirlpool.
    pub fn from_account(account: &Account, address: &str) -> Result<Self> {
        Ok(Self::from_whirlpool(&decode_whirlpool(account)?, address))
    }

    /// Creates a WhirlpoolState from a deserialized Whirlpool.
    pub(crate) fn from_whirlpool(wp: &Whirlpool, address: &str) -> Self {
        Self {
            address: address.to_string(),
            token_mint_a: Pubkey::new_from_array(wp.token_mint_a.to_bytes()),
            token_mint_b: Pubkey::new_from_array(wp.token_mint_b.to_bytes()),
            tick_current: wp.tick_current_index,
            tick_spacing: wp.tick_spacing,
            sqrt_price: wp.sqrt_price,
            price: to_decimal(sqrt_price_to_price(wp.sqrt_price, 0, 0)),
            liquidity: wp.liquidity,
            fee_rate_millionths: wp.fee_rate,
            protocol_fee_rate_bps: wp.protocol_fee_rate,
            fee_growth_global_a: wp.fee_growth_global_a,
            fee_growth_global_b: wp.fee_growth_global_b,
            rewards: rewards(wp)
                .map(|(_, info)| PoolReward {
                    mint: Pubkey::new_from_array(info.mint.to_bytes()),
                    emissions_per_second: info.emissions_per_second_x64,
                })
                .collect(),
        }
    }

    /// Returns the price of token A in token B, adjusted for their decimals.
    #[must_use]
    pub fn price_with_decimals(&self, decimals_a: u8, decimals_b: u8) -> Decimal {
        to_decimal(sqrt_price_to_price(self.sqrt_price, decimals_a, decimals_b))
    }

    /// Returns the fee rate as a fraction (0.0004 is 0.04%).
    #[must_use]
    pub fn fee_rate(&self) -> Decimal {
        Decimal::from(self.fee_rate_millionths) / Decimal::from(FEE_RATE_DENOMINATOR)
    }

    /// Returns the fee rate in basis points. It can be fractional.
    #[must_use]
    pub fn fee_rate_bps(&self) -> Decimal {
        self.fee_rate() * Decimal::from(10_000)
    }

    /// Checks if a tick is within the current range.
    #[must_use]
    pub fn is_tick_in_range(&self, tick_lower: i32, tick_upper: i32) -> bool {
        self.tick_current >= tick_lower && self.tick_current < tick_upper
    }
}

/// The rewards that a pool has, with their index. The others have no mint.
pub(crate) fn rewards(pool: &Whirlpool) -> impl Iterator<Item = (usize, &WhirlpoolRewardInfo)> {
    let infos = pool.reward_infos.iter().enumerate();
    infos.filter(|(_, info)| info.mint.to_bytes() != [0; 32])
}

/// Converts a price to `Decimal`. Every price in the tick range is representable.
fn to_decimal(price: f64) -> Decimal {
    Decimal::from_f64(price).unwrap_or_default()
}

/// Converts a tick index to a price, without adjusting for token decimals.
///
/// Ticks out of bounds are clamped to the closest valid one.
#[must_use]
pub fn tick_to_price(tick: i32) -> Decimal {
    to_decimal(tick_index_to_price(
        tick.clamp(MIN_TICK_INDEX, MAX_TICK_INDEX),
        0,
        0,
    ))
}

/// Converts a price to the nearest valid tick index.
///
/// Prices that are not positive give the minimum tick.
#[must_use]
pub fn price_to_tick(price: Decimal) -> i32 {
    if price <= Decimal::ZERO {
        return MIN_TICK_INDEX;
    }
    let tick = price.to_f64().unwrap_or(f64::MAX).ln() / 1.0001_f64.ln();
    (tick.round() as i32).clamp(MIN_TICK_INDEX, MAX_TICK_INDEX)
}

/// Calculates the tick range for a given price and width.
///
/// `width_pct` is a fraction of the price: 0.1 goes from 5% below to 5% above, like in
/// the simulations. The range is aligned to the tick spacing, and always contains the
/// current tick.
#[must_use]
pub fn calculate_tick_range(
    current_tick: i32,
    width_pct: Decimal,
    tick_spacing: u16,
) -> (i32, i32) {
    let tick_spacing = tick_spacing.max(1);
    let full = get_full_range_tick_indexes(tick_spacing);
    if is_full_range_only(tick_spacing) {
        return (full.tick_lower_index, full.tick_upper_index);
    }

    // Conversions saturate: from 200% there is no lower limit
    let half_width = width_pct.to_f64().unwrap_or_default().abs() / 2.0;
    let ticks = |ratio: f64| (ratio.max(0.0).ln() / 1.0001_f64.ln()) as i32;

    // Round down, also for negative ticks
    let spacing = i32::from(tick_spacing);
    let lower = current_tick
        .saturating_add(ticks(1.0 - half_width))
        .div_euclid(spacing)
        .saturating_mul(spacing);
    let upper = (current_tick
        .saturating_add(ticks(1.0 + half_width))
        .div_euclid(spacing)
        + 1)
    .saturating_mul(spacing);

    (
        lower.max(full.tick_lower_index),
        upper.min(full.tick_upper_index),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::fixtures;
    use rust_decimal_macros::dec;

    #[test]
    fn decodes_a_mainnet_pool() {
        let pool = WhirlpoolState::from_account(&fixtures::pool(), fixtures::POOL_ADDRESS).unwrap();

        assert_eq!(pool.tick_spacing, 4);
        assert_eq!(pool.tick_current, -28179);
        assert_eq!(pool.liquidity, 386_534_819_252_305);
        assert_eq!(pool.sqrt_price, 4_508_889_934_011_639_191);
        assert_eq!(
            pool.token_mint_a.to_string(),
            "So11111111111111111111111111111111111111112"
        );
        assert_eq!(pool.fee_rate(), dec!(0.0004));
        assert_eq!(pool.fee_rate_bps(), dec!(4));
        // SOL has 9 decimals and USDC has 6
        let price = pool.price_with_decimals(9, 6);
        assert!((price - dec!(59.744760273620)).abs() < dec!(0.000000001));
    }

    #[test]
    fn ticks_and_prices_are_inverse() {
        assert_eq!(tick_to_price(0), Decimal::ONE);
        for tick in [-443636, -28179, -1, 0, 1, 100, 443636] {
            assert_eq!(price_to_tick(tick_to_price(tick)), tick);
        }
        assert_eq!(price_to_tick(Decimal::ZERO), MIN_TICK_INDEX);
        assert_eq!(tick_to_price(i32::MAX), tick_to_price(MAX_TICK_INDEX));
    }

    #[test]
    fn ranges_are_aligned_and_contain_the_current_tick() {
        for tick in [-443636, -28179, -128, -100, -64, -1, 0, 1, 63, 64, 443_000] {
            for spacing in [1u16, 4, 64, 128] {
                for width in [dec!(0), dec!(0.001), dec!(0.1), dec!(3)] {
                    let (lower, upper) = calculate_tick_range(tick, width, spacing);
                    let case = format!("tick {tick}, spacing {spacing}, width {width}");

                    assert_eq!(lower % i32::from(spacing), 0, "{case}");
                    assert_eq!(upper % i32::from(spacing), 0, "{case}");
                    assert!(upper <= MAX_TICK_INDEX && lower >= MIN_TICK_INDEX, "{case}");
                    // The lowest initializable tick can be above the minimum tick
                    let full = get_full_range_tick_indexes(spacing);
                    assert!(lower <= tick.max(full.tick_lower_index), "{case}");
                    assert!(tick < upper, "{case}");
                }
            }
        }
        // It used to give (-64, 0), which leaves tick -100 out
        assert_eq!(calculate_tick_range(-100, Decimal::ZERO, 64), (-128, -64));
    }

    #[test]
    fn a_wide_range_is_symmetric_in_price() {
        let (lower, upper) = calculate_tick_range(0, dec!(1), 1);
        assert!((tick_to_price(lower) - dec!(0.5)).abs() < dec!(0.001));
        assert!((tick_to_price(upper) - dec!(1.5)).abs() < dec!(0.001));
    }

    #[test]
    fn full_range_only_pools_get_the_full_range() {
        let (lower, upper) = calculate_tick_range(0, dec!(0.1), 32_896);
        assert_eq!((lower, upper), (-427_648, 427_648));
    }
}
