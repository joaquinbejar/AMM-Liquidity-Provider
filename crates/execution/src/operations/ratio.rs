//! Swap that leaves the tokens in the ratio of a range.

/// A swap to do before opening a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwapPlan {
    /// Whether to sell token A for token B, or the other way.
    pub sell_a: bool,
    /// Amount to sell.
    pub amount: u64,
}

/// Smallest swap, as a fraction of the value. Less than this is not worth its fee.
const MIN_SWAP: f64 = 0.01;

/// Price of a raw unit of token A in raw units of token B.
pub(crate) fn raw_price(sqrt_price: u128) -> f64 {
    (sqrt_price as f64 / 2.0_f64.powi(64)).powi(2)
}

/// Raw amounts of both tokens in each unit of liquidity of a range.
pub(crate) fn tokens_per_liquidity(sqrt_price: u128, (lower, upper): (i32, i32)) -> (f64, f64) {
    let tick_to_sqrt = |tick: i32| 1.0001_f64.powf(f64::from(tick) / 2.0);
    let (lower, upper) = (tick_to_sqrt(lower), tick_to_sqrt(upper));
    let inside = (sqrt_price as f64 / 2.0_f64.powi(64)).clamp(lower, upper);
    (1.0 / inside - 1.0 / upper, inside - lower)
}

/// Calculates the swap that leaves the least tokens out of a new position.
///
/// `sqrt_price` is in Q64.64. The effect of the swap on the price is ignored.
#[must_use]
pub fn plan_swap(
    (held_a, held_b): (u64, u64),
    sqrt_price: u128,
    range: (i32, i32),
    fee_rate: f64,
) -> Option<SwapPlan> {
    let price = raw_price(sqrt_price);

    // Values in token B
    let (value_a, value_b) = (held_a as f64 * price, held_b as f64);
    let total = value_a + value_b;
    if !(total > 0.0 && price > 0.0 && range.0 < range.1) {
        return None;
    }

    let (unit_a, unit_b) = tokens_per_liquidity(sqrt_price, range);
    let share_a = unit_a * price / (unit_a * price + unit_b);

    let excess_a = value_a * (1.0 - share_a) - value_b * share_a;
    // The fee makes the total smaller, so a bit less must be sold
    let (sell_a, value, held) = if excess_a > 0.0 {
        (true, excess_a / (1.0 - share_a * fee_rate), held_a)
    } else {
        (
            false,
            -excess_a / (1.0 - (1.0 - share_a) * fee_rate),
            held_b,
        )
    };
    if value < total * MIN_SWAP {
        return None;
    }
    let amount = if sell_a { value / price } else { value };
    Some(SwapPlan {
        sell_a,
        amount: (amount as u64).min(held),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: u128 = 1 << 64;

    /// Price of A after the swap, in the same units.
    fn after(held: (u64, u64), plan: SwapPlan, price: f64, fee: f64) -> (f64, f64) {
        let (a, b, x) = (held.0 as f64, held.1 as f64, plan.amount as f64);
        if plan.sell_a {
            (a - x, b + x * price * (1.0 - fee))
        } else {
            (a + x / price * (1.0 - fee), b - x)
        }
    }

    #[test]
    fn a_centered_range_needs_half_of_each_token() {
        for held in [(1_000_000, 0), (0, 1_000_000), (900_000, 100_000)] {
            let plan = plan_swap(held, ONE, (-1000, 1000), 0.003).unwrap();
            let (a, b) = after(held, plan, 1.0, 0.003);

            assert!((a / b - 1.0).abs() < 1e-4, "{held:?}: {a} {b}");
        }
    }

    #[test]
    fn the_ratio_follows_the_range_and_the_price() {
        // Price 4, near the lower limit: almost everything must be token A
        let (range, price) = ((13_800, 20_000), 4.0);
        let plan = plan_swap((0, 1_000_000), 2 * ONE, range, 0.0).unwrap();
        let (a, b) = after((0, 1_000_000), plan, price, 0.0);
        let sqrt = |tick: i32| 1.0001_f64.powf(f64::from(tick) / 2.0);
        let expected = (0.5 - 1.0 / sqrt(range.1)) / (2.0 - sqrt(range.0));

        assert!(!plan.sell_a);
        assert!((a / b / expected - 1.0).abs() < 1e-3);
    }

    #[test]
    fn out_of_range_everything_is_one_token() {
        let above = plan_swap((1_000, 1_000), ONE, (100, 200), 0.0).unwrap();
        assert_eq!((above.sell_a, above.amount), (false, 1_000));

        let below = plan_swap((1_000, 1_000), ONE, (-200, -100), 0.0).unwrap();
        assert_eq!((below.sell_a, below.amount), (true, 1_000));
    }

    #[test]
    fn small_and_impossible_swaps_are_skipped() {
        assert_eq!(plan_swap((500_000, 501_000), ONE, (-1000, 1000), 0.0), None);
        assert_eq!(plan_swap((0, 0), ONE, (-1000, 1000), 0.0), None);
        assert_eq!(plan_swap((1, 1), 0, (-1000, 1000), 0.0), None);
    }
}
