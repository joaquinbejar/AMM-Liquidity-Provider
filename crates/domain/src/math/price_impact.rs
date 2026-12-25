//! Price impact estimation for swaps.
//!
//! Price impact is how much worse the average price of a swap is than the spot
//! price: `amount_in / (reserve_in + amount_in)`.

use crate::math::range_position::sqrt;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;

/// Estimates the price impact of a swap in a constant product pool.
///
/// # Arguments
/// * `amount_in` - Amount being sold, after fees
/// * `reserve_in` - Reserve of the token being sold
///
/// # Returns
/// Price impact as a decimal (e.g., 0.01 = 1%)
#[must_use]
pub fn estimate_price_impact_constant_product(amount_in: Decimal, reserve_in: Decimal) -> Decimal {
    if reserve_in <= Decimal::ZERO {
        return Decimal::ONE; // 100% impact if no liquidity
    }
    if amount_in <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    match reserve_in.checked_add(amount_in) {
        Some(total) => amount_in / total,
        // The same division, with numbers that fit
        None => {
            let amount_in = amount_in / Decimal::TEN;
            amount_in / (reserve_in / Decimal::TEN + amount_in)
        }
    }
}

/// Virtual reserve of the token being sold: L / sqrt(P) for token A, L * sqrt(P) for token B.
///
/// Reserves that do not fit in a `Decimal` are its maximum. Returns `None` if the
/// price is not valid.
fn virtual_reserve(liquidity: u128, price: Decimal, a_to_b: bool) -> Option<Decimal> {
    const SCALE: u64 = 1_000_000_000_000;
    let sqrt_price = sqrt(price).filter(|sqrt_price| !sqrt_price.is_zero())?;
    // A `u128` can be larger than the maximum of `Decimal`
    let (liquidity, scale) = match Decimal::from_u128(liquidity) {
        Some(liquidity) => (liquidity, Decimal::ONE),
        None => (
            Decimal::from_u128(liquidity / u128::from(SCALE))?,
            Decimal::from(SCALE),
        ),
    };
    let reserve = if a_to_b {
        liquidity.checked_div(sqrt_price)
    } else {
        liquidity.checked_mul(sqrt_price)
    };
    let reserve = reserve.and_then(|reserve| reserve.checked_mul(scale));
    Some(reserve.unwrap_or(Decimal::MAX))
}

/// Estimates the price impact of a swap in a concentrated liquidity pool.
///
/// It is exact while the swap does not leave the range of the active liquidity,
/// and a lower bound if the liquidity decreases beyond it.
///
/// # Arguments
/// * `amount_in` - Raw amount being sold
/// * `liquidity` - Active liquidity of the pool
/// * `price` - Current raw price (raw token B per raw token A)
/// * `fee_rate` - Fee rate as decimal (e.g., 0.003)
/// * `a_to_b` - True if token A is sold
///
/// # Returns
/// Estimated price impact as a decimal, 1 if there is no liquidity
#[must_use]
pub fn estimate_price_impact_clmm(
    amount_in: Decimal,
    liquidity: u128,
    price: Decimal,
    fee_rate: Decimal,
    a_to_b: bool,
) -> Decimal {
    match virtual_reserve(liquidity, price, a_to_b) {
        Some(reserve) => {
            estimate_price_impact_constant_product(amount_in * (Decimal::ONE - fee_rate), reserve)
        }
        None => Decimal::ONE,
    }
}

/// Calculates the average execution price of a swap given its price impact.
///
/// # Arguments
/// * `spot_price` - Current spot price
/// * `price_impact` - Price impact as decimal (e.g., 0.01 = 1%)
/// * `is_buy` - True if buying the base token (price goes up)
///
/// # Returns
/// Expected execution price
#[must_use]
pub fn calculate_execution_price(
    spot_price: Decimal,
    price_impact: Decimal,
    is_buy: bool,
) -> Decimal {
    let factor = Decimal::ONE - price_impact;
    if is_buy {
        // The impact is on what is received, so the price paid is its inverse
        spot_price.checked_div(factor).unwrap_or(Decimal::MAX)
    } else {
        spot_price * factor
    }
}

/// Calculates slippage from spot price to execution price.
///
/// # Arguments
/// * `spot_price` - Current spot price
/// * `execution_price` - Actual execution price
///
/// # Returns
/// Distance to the spot price as a decimal
#[must_use]
pub fn calculate_slippage(spot_price: Decimal, execution_price: Decimal) -> Decimal {
    if spot_price.is_zero() {
        return Decimal::ZERO;
    }

    ((execution_price - spot_price) / spot_price).abs()
}

/// Estimates the maximum swap for a given price impact, before fees.
///
/// # Arguments
/// * `max_impact` - Maximum acceptable price impact (e.g., 0.01 = 1%)
/// * `liquidity` - Active liquidity of the pool
/// * `price` - Current raw price
/// * `a_to_b` - True if token A is sold
///
/// # Returns
/// Maximum raw amount to sell
#[must_use]
pub fn estimate_max_swap_for_impact(
    max_impact: Decimal,
    liquidity: u128,
    price: Decimal,
    a_to_b: bool,
) -> Decimal {
    if max_impact <= Decimal::ZERO || max_impact >= Decimal::ONE {
        return Decimal::ZERO;
    }

    // From: impact = amount / (reserve + amount)
    virtual_reserve(liquidity, price, a_to_b)
        .and_then(|reserve| (max_impact / (Decimal::ONE - max_impact)).checked_mul(reserve))
        .unwrap_or(Decimal::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn impact_matches_the_real_output_of_the_pool() {
        // Reserves 1000 A and 4000 B, spot price 4. Selling 250 A gives 800 B: price 3.2
        let impact = estimate_price_impact_constant_product(dec!(250), dec!(1000));

        assert_eq!(impact, dec!(0.2));
        assert_eq!(calculate_execution_price(dec!(4), impact, false), dec!(3.2));
    }

    #[test]
    fn buying_matches_the_real_output_of_the_pool() {
        // Selling 1000 B gives 200 A: price 5
        let impact = estimate_price_impact_constant_product(dec!(1000), dec!(4000));

        assert_eq!(impact, dec!(0.2));
        assert_eq!(calculate_execution_price(dec!(4), impact, true), dec!(5));
    }

    #[test]
    fn clmm_uses_the_reserve_of_the_token_sold() {
        // L = 2000 at price 4 is the same pool: 1000 A and 4000 B
        let sell_a = estimate_price_impact_clmm(dec!(250), 2000, dec!(4), dec!(0), true);
        let sell_b = estimate_price_impact_clmm(dec!(1000), 2000, dec!(4), dec!(0), false);

        assert_eq!((sell_a, sell_b), (dec!(0.2), dec!(0.2)));
    }

    #[test]
    fn max_swap_is_the_inverse_of_the_impact() {
        for a_to_b in [true, false] {
            let amount = estimate_max_swap_for_impact(dec!(0.2), 2000, dec!(4), a_to_b);
            let impact = estimate_price_impact_clmm(amount, 2000, dec!(4), dec!(0), a_to_b);
            assert_eq!(impact, dec!(0.2));
        }
    }

    #[test]
    fn extreme_values_do_not_panic() {
        let impact = |liquidity| {
            estimate_price_impact_clmm(dec!(1000), liquidity, dec!(4), dec!(0.003), true)
        };
        assert_eq!(impact(0), dec!(1));
        // The more liquidity, the less impact
        assert!(impact(u128::MAX) < dec!(0.000001));
        assert_eq!(
            estimate_price_impact_constant_product(Decimal::MAX, Decimal::MAX),
            dec!(0.5)
        );
        assert_eq!(
            calculate_execution_price(dec!(4), dec!(1), true),
            Decimal::MAX
        );
    }

    #[test]
    fn test_calculate_slippage() {
        assert_eq!(calculate_slippage(dec!(100), dec!(101)), dec!(0.01));
    }
}
