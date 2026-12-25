//! Whether a rebalance is worth its cost, in USD.

use crate::operations::{plan_swap, raw_price, tokens_per_liquidity};
use chrono::{DateTime, TimeDelta, Utc};
use clmm_lp_protocols::prelude::{PoolReward, PositionSnapshot, WhirlpoolState};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use solana_sdk::pubkey::Pubkey;
use std::collections::{HashMap, VecDeque};

/// Time with fees that must be measured before trusting them.
const MIN_WINDOW: TimeDelta = TimeDelta::hours(1);

/// Time with fees that is remembered.
const MAX_WINDOW: TimeDelta = TimeDelta::hours(24);

/// Lamports of the signatures of a rebalance: three transactions of three.
const SIGNATURE_LAMPORTS: u64 = 3 * 3 * 5_000;

const LAMPORTS_PER_SOL: f64 = 1e9;

/// Measures the fees that a pool pays to each unit of liquidity in range.
#[derive(Debug, Default)]
pub struct FeeGrowth {
    samples: VecDeque<(DateTime<Utc>, u128, u128)>,
}

impl FeeGrowth {
    /// Adds the state of the pool at a moment.
    pub fn record(&mut self, pool: &WhirlpoolState, now: DateTime<Utc>) {
        self.samples
            .push_back((now, pool.fee_growth_global_a, pool.fee_growth_global_b));
        while self
            .samples
            .front()
            .is_some_and(|(time, ..)| now - *time > MAX_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// Raw fees of both tokens per hour and unit of liquidity, or `None` if it was
    /// not measured for long enough.
    #[must_use]
    pub fn per_hour(&self) -> Option<(f64, f64)> {
        let (start, start_a, start_b) = self.samples.front()?;
        let (end, end_a, end_b) = self.samples.back()?;
        let elapsed = *end - *start;
        if elapsed < MIN_WINDOW {
            return None;
        }
        let hours = elapsed.num_seconds() as f64 / 3600.0;
        // The counters of the chain are in Q64.64, and can overflow
        let rate =
            |end: u128, start: u128| end.wrapping_sub(start) as f64 / 2.0_f64.powi(64) / hours;
        Some((rate(*end_a, *start_a), rate(*end_b, *start_b)))
    }
}

/// USD prices that a rebalance needs.
#[derive(Debug, Clone, Copy)]
pub struct RebalancePrices {
    /// Token A.
    pub token_a: Decimal,
    /// Token B.
    pub token_b: Decimal,
    /// SOL, that pays the transactions.
    pub sol: Decimal,
}

/// Rewards of a pool in USD, per hour and unit of liquidity in range. The ones without
/// a price or decimals do not count.
#[must_use]
pub fn rewards_per_hour(
    pool: &WhirlpoolState,
    prices: &HashMap<Pubkey, Decimal>,
    decimals: &HashMap<Pubkey, u8>,
) -> f64 {
    if pool.liquidity == 0 {
        return 0.0;
    }
    let usd_per_second = |reward: &PoolReward| {
        let price = prices.get(&reward.mint)?.to_f64()?;
        let unit = 10.0_f64.powi((*decimals.get(&reward.mint)?).into());
        Some(reward.emissions_per_second as f64 / 2.0_f64.powi(64) / unit * price)
    };
    let total: f64 = pool.rewards.iter().filter_map(usd_per_second).sum();
    total * 3600.0 / pool.liquidity as f64
}

/// Cost of a rebalance, and what the new position would earn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaybackCheck {
    /// Highest cost: the swap with all its slippage, and the transactions.
    pub cost_usd: f64,
    /// Fees and rewards per hour in range, if the pool goes on like lately.
    pub income_usd_per_hour: f64,
}

impl PaybackCheck {
    /// Compares the cost and the income of moving a position to a new range. The rewards
    /// are in USD per hour and unit of liquidity.
    ///
    /// What the current range earns is not subtracted: the types that move the range
    /// before the price leaves it would never do it.
    #[must_use]
    pub fn new(
        snapshot: &PositionSnapshot,
        range: (i32, i32),
        slippage_bps: u16,
        max_priority_fee_lamports: u64,
        prices: RebalancePrices,
        (growth_a, growth_b): (f64, f64),
        rewards_usd: f64,
    ) -> Self {
        let pool = &snapshot.pool;
        let usd = |price: Decimal, decimals: u8| {
            price.to_f64().unwrap_or_default() / 10.0_f64.powi(decimals.into())
        };
        let usd_a = usd(prices.token_a, snapshot.decimals_a);
        let usd_b = usd(prices.token_b, snapshot.decimals_b);
        let held = (
            snapshot.amount_a.saturating_add(snapshot.fees_a),
            snapshot.amount_b.saturating_add(snapshot.fees_b),
        );
        let fee_rate = pool.fee_rate().to_f64().unwrap_or_default();

        let swapped = plan_swap(held, pool.sqrt_price, range, fee_rate).map_or(0.0, |plan| {
            let price = if plan.sell_a {
                raw_price(pool.sqrt_price)
            } else {
                1.0
            };
            plan.amount as f64 * price * usd_b
        });
        let lamports = SIGNATURE_LAMPORTS + 3 * max_priority_fee_lamports;
        let cost_usd = swapped * (fee_rate + f64::from(slippage_bps) / 10_000.0)
            + lamports as f64 / LAMPORTS_PER_SOL * prices.sol.to_f64().unwrap_or_default();

        let (unit_a, unit_b) = tokens_per_liquidity(pool.sqrt_price, range);
        let value = held.0 as f64 * usd_a + held.1 as f64 * usd_b;
        let liquidity = value / (unit_a * usd_a + unit_b * usd_b);
        Self {
            cost_usd,
            income_usd_per_hour: liquidity * (growth_a * usd_a + growth_b * usd_b + rewards_usd),
        }
    }

    /// Hours in range that pay the cost.
    #[must_use]
    pub fn hours(&self) -> f64 {
        self.cost_usd / self.income_usd_per_hour
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::pnl_fixtures::snapshot;
    use rust_decimal_macros::dec;

    #[test]
    fn fees_are_measured_for_an_hour_at_least() {
        let mut growth = FeeGrowth::default();
        let mut pool = snapshot(1, 1).pool;
        let start = Utc::now();
        pool.fee_growth_global_a = u128::MAX;
        pool.fee_growth_global_b = 0;
        growth.record(&pool, start);
        assert_eq!(growth.per_hour(), None);

        // The first counter overflows
        pool.fee_growth_global_a = (4 << 64) - 1;
        pool.fee_growth_global_b = 1 << 64;
        growth.record(&pool, start + TimeDelta::hours(2));

        assert_eq!(growth.per_hour(), Some((2.0, 0.5)));

        growth.record(&pool, start + TimeDelta::hours(25));
        let (fees_a, _) = growth.per_hour().unwrap();
        assert_eq!(fees_a, 0.0, "the first sample is too old");
    }

    #[test]
    fn the_cost_is_compared_with_the_fees() {
        let mut snapshot = snapshot(2_000_000, 0);
        snapshot.pool.sqrt_price = 1 << 64;
        snapshot.pool.fee_rate_millionths = 3_000;
        snapshot.decimals_a = 6;
        snapshot.decimals_b = 6;
        snapshot.fees_a = 0;
        snapshot.fees_b = 0;
        let prices = RebalancePrices {
            token_a: dec!(100),
            token_b: dec!(100),
            sol: dec!(0),
        };
        let check =
            |growth| PaybackCheck::new(&snapshot, (-1000, 1000), 70, 0, prices, growth, 0.0);

        // Half of 200 USD is swapped, with a 0.3% fee and 0.7% of slippage
        let cost = check((1e-6, 0.0)).cost_usd;
        assert!((cost - 1.0).abs() < 0.01, "{cost}");

        let slow = check((1e-6, 0.0));
        let fast = check((1e-5, 0.0));
        assert!((slow.hours() / fast.hours() - 10.0).abs() < 1e-6);
        assert_eq!(check((0.0, 0.0)).hours(), f64::INFINITY);
    }

    #[test]
    fn rewards_are_shared_by_the_liquidity_in_range() {
        let mut pool = snapshot(1, 1).pool;
        let (mint, unknown) = (Pubkey::new_unique(), Pubkey::new_unique());
        // One token of 6 decimals per second
        pool.rewards = [mint, unknown]
            .map(|mint| PoolReward {
                mint,
                emissions_per_second: 1_000_000 << 64,
            })
            .to_vec();
        pool.liquidity = 1_000;
        let prices = HashMap::from([(mint, dec!(0.5))]);
        let decimals = HashMap::from([(mint, 6)]);

        assert_eq!(rewards_per_hour(&pool, &prices, &decimals), 1.8);
        pool.liquidity = 0;
        assert_eq!(rewards_per_hour(&pool, &prices, &decimals), 0.0);
    }
}
