use crate::math::range_position::{RangePosition, value_of};
use crate::value_objects::{price::Price, price_range::PriceRange};
use rust_decimal::Decimal;
use rust_decimal::prelude::*;

/// Calculates Impermanent Loss for a constant product pool.
/// formula: 2 * sqrt(price_ratio) / (1 + price_ratio) - 1
///
/// # Arguments
///
/// * `entry_price` - The price at which the position was opened (token1/token0)
/// * `current_price` - The current price (token1/token0)
///
/// # Returns
///
/// * `Decimal` - The impermanent loss as a negative percentage (e.g., -0.05 for 5% loss)
pub fn calculate_il_constant_product(
    entry_price: Decimal,
    current_price: Decimal,
) -> Result<Decimal, &'static str> {
    if entry_price.is_zero() {
        return Err("Entry price cannot be zero");
    }

    let price_ratio = current_price / entry_price;

    // sqrt is not directly available on Decimal in all versions/features,
    // but rust_decimal typically supports it via `MathematicalOps` feature or similar if enabled.
    // Since we added `rust_decimal = "1.33"`, we should check if `maths` feature is needed.
    // For now, we can convert to f64 for sqrt and back, or assume feature is available.
    // Let's use f64 for simplicity as IL is an estimation.

    let ratio_f64 = price_ratio.to_f64().ok_or("Overflow converting to f64")?;
    let sqrt_ratio = ratio_f64.sqrt();

    let numerator = 2.0 * sqrt_ratio;
    let denominator = 1.0 + ratio_f64;

    let result_f64 = (numerator / denominator) - 1.0;

    Decimal::from_f64(result_f64).ok_or("Overflow converting result")
}

/// Calculates Impermanent Loss for a concentrated liquidity position.
///
/// Compares the position at `current_price` with holding the tokens it had at
/// `entry_price`. The result is a fraction, never positive (-0.05 is a 5% loss).
///
/// # Errors
/// Returns an error if the prices or the range are not valid.
pub fn calculate_il_concentrated(
    entry_price: Decimal,
    current_price: Decimal,
    price_lower: Decimal,
    price_upper: Decimal,
) -> Result<Decimal, &'static str> {
    if entry_price <= Decimal::ZERO {
        return Err("Entry price must be positive");
    }
    let range = PriceRange::new(Price::new(price_lower), Price::new(price_upper));
    let position = RangePosition::new(&range, Decimal::ONE)?;

    let held = value_of(position.amounts(entry_price)?, current_price)?;
    let value = position.value(current_price)?;
    if held.is_zero() {
        return Ok(Decimal::ZERO);
    }

    // The minimum only removes rounding dust
    Ok((value / held - Decimal::ONE).min(Decimal::ZERO))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_il_constant_product() {
        // Price doubles: 100 -> 200. Ratio = 2.
        // IL = 2*sqrt(2)/(1+2) - 1 = 2*1.4142/3 - 1 = 0.9428 - 1 = -0.0572 (5.72%)
        let entry = Decimal::from(100);
        let curr = Decimal::from(200);
        let il = calculate_il_constant_product(entry, curr).unwrap();

        let expected = Decimal::from_f64(-0.05719).unwrap();
        let diff = (il - expected).abs();
        assert!(diff < Decimal::from_f64(0.0001).unwrap());
    }

    #[test]
    fn test_calculate_il_concentrated() {
        // Range 90-110. Entry 100. Current 100. IL should be 0.
        let entry = Decimal::from(100);
        let curr = Decimal::from(100);
        let lower = Decimal::from(90);
        let upper = Decimal::from(110);

        let il = calculate_il_concentrated(entry, curr, lower, upper).unwrap();
        assert!(il.abs() < Decimal::from_f64(0.000001).unwrap());

        // A price rise sells token A on the way, so the position is worth less than holding
        let curr_up = Decimal::from(105);
        let il_up = calculate_il_concentrated(entry, curr_up, lower, upper).unwrap();
        assert!(il_up < Decimal::ZERO);
    }

    #[test]
    fn il_matches_a_hand_calculation_and_is_never_positive() {
        let d = Decimal::from;
        // sqrt: lower 8, entry 10, upper 12.5. Held: 0.02 A and 2 B per unit of liquidity.
        // At 50: value 0.045 * 50 = 2.25, held 0.02 * 50 + 2 = 3
        let upper = Decimal::new(15625, 2);
        let il = calculate_il_concentrated(d(100), d(50), d(64), upper).unwrap();
        assert_eq!(il.round_dp(20), Decimal::new(-25, 2));

        for price in 1..400 {
            let il = calculate_il_concentrated(d(100), d(price), d(64), upper).unwrap();
            assert!(il <= Decimal::ZERO, "IL at {price}: {il}");
        }
    }
}
