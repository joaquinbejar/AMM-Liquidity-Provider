use primitive_types::U256;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};

/// Represents an amount with decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Amount {
    /// The raw amount.
    pub raw: U256,
    /// The number of decimals.
    pub decimals: u8,
}

impl Amount {
    /// Creates a new Amount.
    pub fn new(raw: U256, decimals: u8) -> Self {
        Self { raw, decimals }
    }

    /// Creates an Amount from a decimal, rounding down.
    ///
    /// Returns `None` if it is negative or does not fit.
    #[must_use]
    pub fn from_decimal(d: Decimal, decimals: u8) -> Option<Self> {
        let whole = d.trunc().to_u128()?;
        let scale = U256::from(10u8).checked_pow(U256::from(decimals))?;

        // The fraction has at most 28 digits, so it is handled apart
        let fraction = d.fract().normalize();
        let digits = U256::from(fraction.mantissa().to_u128()?);
        let divisor = U256::from(10u8).checked_pow(U256::from(fraction.scale()))?;

        let raw = U256::from(whole)
            .checked_mul(scale)?
            .checked_add(digits.checked_mul(scale)? / divisor)?;
        Some(Self { raw, decimals })
    }

    /// Converts the Amount to a decimal, dropping the digits that do not fit.
    ///
    /// Returns `None` if the amount is too large.
    #[must_use]
    pub fn to_decimal(&self) -> Option<Decimal> {
        let mut raw = self.raw;
        let mut scale = u32::from(self.decimals);
        let max = U256::from(Decimal::MAX.mantissa().unsigned_abs());

        while raw > max || scale > Decimal::MAX_SCALE {
            scale = scale.checked_sub(1)?;
            raw /= U256::from(10u8);
        }
        Decimal::try_from_i128_with_scale(i128::try_from(raw.low_u128()).ok()?, scale).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn converts_both_ways() {
        let amount = Amount::from_decimal(dec!(1234.567891234), 9).unwrap();

        assert_eq!(amount.raw, U256::from(1_234_567_891_234u64));
        assert_eq!(amount.to_decimal(), Some(dec!(1234.567891234)));
        // Digits beyond the token decimals are dropped
        assert_eq!(
            Amount::from_decimal(dec!(0.129), 2).unwrap().raw,
            U256::from(12)
        );
    }

    #[test]
    fn extreme_values_do_not_panic() {
        assert_eq!(Amount::from_decimal(dec!(-1), 6), None);
        assert_eq!(Amount::from_decimal(Decimal::MAX, 255), None);
        assert!(Amount::from_decimal(dec!(1), 30).is_some());

        assert_eq!(Amount::new(U256::MAX, 0).to_decimal(), None);
        assert_eq!(Amount::new(U256::one(), 255).to_decimal(), Some(dec!(0)));
        // Above 128 bits, but it fits once the decimals are applied
        let large = Amount::new(U256::from(10u8).pow(U256::from(40)), 30);
        assert_eq!(large.to_decimal(), Some(dec!(10000000000)));
    }
}
