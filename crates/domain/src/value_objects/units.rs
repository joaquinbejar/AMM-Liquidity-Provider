//! Types for values that are easy to mix up. They cannot hold an invalid value.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};

/// Fee rate in millionths, the unit used by Whirlpools (3000 is 0.3%).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct FeeRate(u32);

impl FeeRate {
    /// Millionths in 100%.
    const ONE: u32 = 1_000_000;

    /// Creates a fee rate from millionths. `None` above 100%.
    #[must_use]
    pub const fn from_millionths(millionths: u32) -> Option<Self> {
        if millionths > Self::ONE {
            None
        } else {
            Some(Self(millionths))
        }
    }

    /// Creates a fee rate from basis points (30 is 0.3%). `None` above 100%.
    #[must_use]
    pub const fn from_bps(bps: u32) -> Option<Self> {
        match bps.checked_mul(100) {
            Some(millionths) => Self::from_millionths(millionths),
            None => None,
        }
    }

    /// Creates a fee rate from a fraction (0.003 is 0.3%). `None` outside 0 to 1.
    #[must_use]
    pub fn from_decimal(fraction: Decimal) -> Option<Self> {
        let millionths = fraction.checked_mul(Decimal::from(Self::ONE))?.round();
        Self::from_millionths(millionths.to_u32()?)
    }

    /// Returns the rate in millionths.
    #[must_use]
    pub const fn millionths(self) -> u32 {
        self.0
    }

    /// Returns the rate as a fraction (0.003 is 0.3%).
    #[must_use]
    pub fn as_decimal(self) -> Decimal {
        Decimal::new(i64::from(self.0), 6)
    }
}

impl TryFrom<u32> for FeeRate {
    type Error = &'static str;

    fn try_from(millionths: u32) -> Result<Self, Self::Error> {
        Self::from_millionths(millionths).ok_or("Fee rate above 100%")
    }
}

impl From<FeeRate> for u32 {
    fn from(rate: FeeRate) -> Self {
        rate.0
    }
}

/// Tick index, within the limits of Whirlpools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i32", into = "i32")]
pub struct Tick(i32);

impl Tick {
    /// Lowest tick.
    pub const MIN: Self = Self(-443_636);
    /// Highest tick.
    pub const MAX: Self = Self(443_636);

    /// Creates a tick. `None` outside the limits.
    #[must_use]
    pub const fn new(index: i32) -> Option<Self> {
        if index < Self::MIN.0 || index > Self::MAX.0 {
            None
        } else {
            Some(Self(index))
        }
    }

    /// Returns the index.
    #[must_use]
    pub const fn index(self) -> i32 {
        self.0
    }
}

impl TryFrom<i32> for Tick {
    type Error = &'static str;

    fn try_from(index: i32) -> Result<Self, Self::Error> {
        Self::new(index).ok_or("Tick out of bounds")
    }
}

impl From<Tick> for i32 {
    fn from(tick: Tick) -> Self {
        tick.0
    }
}

/// Value in US dollars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct Usd(pub Decimal);

/// Amount of SOL in lamports.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct Lamports(pub u64);

impl Lamports {
    /// Returns the amount in SOL.
    #[must_use]
    pub fn as_sol(self) -> Decimal {
        Decimal::from_i128_with_scale(i128::from(self.0), 9)
    }

    /// Values the amount at a SOL price. `None` if it overflows.
    #[must_use]
    pub fn to_usd(self, sol_price: Usd) -> Option<Usd> {
        self.as_sol().checked_mul(sol_price.0).map(Usd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn fee_rate_units_agree() {
        let rate = FeeRate::from_bps(30).unwrap();

        assert_eq!(rate.millionths(), 3_000);
        assert_eq!(rate.as_decimal(), dec!(0.003));
        assert_eq!(FeeRate::from_decimal(dec!(0.003)), Some(rate));
    }

    #[test]
    fn invalid_values_are_rejected() {
        assert_eq!(FeeRate::from_bps(10_001), None);
        assert_eq!(FeeRate::from_bps(u32::MAX), None);
        assert_eq!(FeeRate::from_decimal(dec!(-0.1)), None);
        assert_eq!(FeeRate::from_decimal(Decimal::MAX), None);
        assert_eq!(Tick::new(443_637), None);
        assert_eq!(Tick::new(i32::MIN), None);
    }

    #[test]
    fn lamports_are_valued_in_usd() {
        let fee = Lamports(5_000_000);

        assert_eq!(fee.as_sol(), dec!(0.005));
        assert_eq!(fee.to_usd(Usd(dec!(60))), Some(Usd(dec!(0.3))));
        assert_eq!(Lamports(u64::MAX).to_usd(Usd(Decimal::MAX)), None);
    }
}
