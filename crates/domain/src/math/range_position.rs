//! Token amounts and value of a concentrated liquidity position.
//!
//! Everything is in token units (not raw amounts), with the price as token B
//! per token A. Values are in token B.

use crate::value_objects::price_range::PriceRange;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};

const OVERFLOW: &str = "Overflow";

/// Square root with the full precision of `Decimal`. `None` for negative numbers.
#[must_use]
pub fn sqrt(value: Decimal) -> Option<Decimal> {
    if value.is_zero() {
        return Some(Decimal::ZERO);
    }
    let estimate = Decimal::from_f64(value.to_f64()?.sqrt())?;
    if estimate.is_zero() {
        return None;
    }
    // One Newton step takes the 16 digits of f64 to 28
    estimate
        .checked_add(value.checked_div(estimate)?)?
        .checked_div(Decimal::TWO)
}

/// Liquidity in a price range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangePosition {
    sqrt_lower: Decimal,
    sqrt_upper: Decimal,
    liquidity: Decimal,
}

impl RangePosition {
    /// Creates a position with a given liquidity.
    ///
    /// # Errors
    /// Returns an error if the range is empty or not positive.
    pub fn new(range: &PriceRange, liquidity: Decimal) -> Result<Self, &'static str> {
        let (lower, upper) = (range.lower_price.value, range.upper_price.value);
        if lower <= Decimal::ZERO || lower >= upper {
            return Err("Invalid range");
        }
        if liquidity < Decimal::ZERO {
            return Err("Liquidity cannot be negative");
        }
        Ok(Self {
            sqrt_lower: sqrt(lower).ok_or(OVERFLOW)?,
            sqrt_upper: sqrt(upper).ok_or(OVERFLOW)?,
            liquidity,
        })
    }

    /// Opens a position worth `value` at the current price.
    ///
    /// # Errors
    /// Returns an error if the range, the price or the value are not valid.
    pub fn open(range: &PriceRange, price: Decimal, value: Decimal) -> Result<Self, &'static str> {
        if price <= Decimal::ZERO {
            return Err("Price must be positive");
        }
        let mut position = Self::new(range, Decimal::ONE)?;
        let unit_value = position.value(price)?;
        position.liquidity = value.checked_div(unit_value).ok_or(OVERFLOW)?;
        if position.liquidity < Decimal::ZERO {
            return Err("Value cannot be negative");
        }
        Ok(position)
    }

    /// Returns the liquidity.
    #[must_use]
    pub fn liquidity(&self) -> Decimal {
        self.liquidity
    }

    /// Returns the amounts of token A and token B at a price.
    ///
    /// # Errors
    /// Returns an error if the price is negative or the result overflows.
    pub fn amounts(&self, price: Decimal) -> Result<(Decimal, Decimal), &'static str> {
        let current = sqrt(price)
            .ok_or("Invalid price")?
            .clamp(self.sqrt_lower, self.sqrt_upper);

        let amount_a = self
            .liquidity
            .checked_mul(self.sqrt_upper - current)
            .and_then(|n| n.checked_div(current.checked_mul(self.sqrt_upper)?))
            .ok_or(OVERFLOW)?;
        let amount_b = self
            .liquidity
            .checked_mul(current - self.sqrt_lower)
            .ok_or(OVERFLOW)?;
        Ok((amount_a, amount_b))
    }

    /// Returns the value at a price, in token B.
    ///
    /// # Errors
    /// Returns an error if the price is negative or the result overflows.
    pub fn value(&self, price: Decimal) -> Result<Decimal, &'static str> {
        value_of(self.amounts(price)?, price)
    }
}

/// Values some token amounts at a price, in token B.
///
/// # Errors
/// Returns an error if the result overflows.
pub fn value_of(
    (amount_a, amount_b): (Decimal, Decimal),
    price: Decimal,
) -> Result<Decimal, &'static str> {
    amount_a
        .checked_mul(price)
        .and_then(|a| a.checked_add(amount_b))
        .ok_or(OVERFLOW)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value_objects::price::Price;
    use rust_decimal_macros::dec;

    fn range(lower: Decimal, upper: Decimal) -> PriceRange {
        PriceRange::new(Price::new(lower), Price::new(upper))
    }

    #[test]
    fn sqrt_is_exact_to_28_digits() {
        assert_eq!(sqrt(dec!(144)), Some(dec!(12)));
        let root = sqrt(dec!(2)).unwrap();
        assert!((root * root - dec!(2)).abs() < dec!(0.00000000000000000000000001));
        assert_eq!(sqrt(dec!(-1)), None);
    }

    #[test]
    fn amounts_match_a_hand_calculation() {
        // sqrt: lower 8, current 10, upper 12.5
        let position = RangePosition::new(&range(dec!(64), dec!(156.25)), dec!(100)).unwrap();

        // a = 100 * (1/10 - 1/12.5) = 2, b = 100 * (10 - 8) = 200
        assert_eq!(position.amounts(dec!(100)), Ok((dec!(2), dec!(200))));
        assert_eq!(position.value(dec!(100)), Ok(dec!(400)));
        // Below the range all is token A, above it all is token B
        assert_eq!(position.amounts(dec!(50)), Ok((dec!(4.5), dec!(0))));
        assert_eq!(position.amounts(dec!(200)), Ok((dec!(0), dec!(450))));
    }

    #[test]
    fn open_uses_all_the_value() {
        let range = range(dec!(64), dec!(156.25));
        let position = RangePosition::open(&range, dec!(100), dec!(800)).unwrap();

        assert_eq!(position.liquidity(), dec!(200));
        assert_eq!(position.value(dec!(100)), Ok(dec!(800)));
    }

    #[test]
    fn invalid_input_is_an_error() {
        assert!(RangePosition::new(&range(dec!(0), dec!(1)), dec!(1)).is_err());
        assert!(RangePosition::new(&range(dec!(2), dec!(2)), dec!(1)).is_err());
        assert!(RangePosition::open(&range(dec!(1), dec!(2)), dec!(0), dec!(1)).is_err());
        assert!(RangePosition::open(&range(dec!(1), dec!(2)), dec!(1), dec!(-1)).is_err());
        assert!(
            RangePosition::new(&range(dec!(1), dec!(4)), Decimal::MAX)
                .and_then(|p| p.value(dec!(4)))
                .is_ok()
        );
    }
}
