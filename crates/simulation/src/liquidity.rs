use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;

/// Trait to model the active liquidity of the pool.
///
/// Liquidity is in token units, like in `RangePosition`, not the raw value of
/// the chain. See [`ConstantLiquidity::from_raw`].
pub trait LiquidityModel {
    /// Returns the active liquidity of the rest of the pool at a step and price.
    fn liquidity(&self, step: usize, price: Decimal) -> Decimal;
}

/// Same active liquidity at every price.
#[derive(Debug, Clone)]
pub struct ConstantLiquidity(pub Decimal);

impl ConstantLiquidity {
    /// Converts the liquidity of an on-chain pool. `None` if it does not fit.
    #[must_use]
    pub fn from_raw(raw: u128, decimals_a: u8, decimals_b: u8) -> Option<Self> {
        let exponent = (f64::from(decimals_a) + f64::from(decimals_b)) / 2.0;
        Decimal::from_f64(raw as f64 / 10f64.powf(exponent)).map(Self)
    }
}

impl LiquidityModel for ConstantLiquidity {
    fn liquidity(&self, _step: usize, _price: Decimal) -> Decimal {
        self.0
    }
}

/// Active liquidity of each step, whatever the price of the simulation. After the last
/// one, it does not change.
#[derive(Debug, Clone)]
pub struct HistoricalLiquidity(pub Vec<Decimal>);

impl LiquidityModel for HistoricalLiquidity {
    fn liquidity(&self, step: usize, _price: Decimal) -> Decimal {
        let known = self.0.get(step).or(self.0.last());
        known.copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clmm_lp_domain::prelude::{Price, PriceRange, RangePosition};
    use rust_decimal_macros::dec;

    #[test]
    fn the_last_liquidity_does_not_change() {
        let history = HistoricalLiquidity(vec![dec!(5), dec!(7)]);
        let at = |step| history.liquidity(step, Decimal::ONE);
        assert_eq!((at(0), at(1), at(9)), (dec!(5), dec!(7), dec!(7)));
    }

    #[test]
    fn raw_liquidity_uses_the_same_units_as_positions() {
        let position = |raw| {
            let liquidity = ConstantLiquidity::from_raw(raw, 9, 6).unwrap().0;
            let range = PriceRange::new(Price::new(dec!(1)), Price::new(dec!(4)));
            RangePosition::new(&range, liquidity).unwrap()
        };

        // L = 10^7.5 raw is 1 in token units
        let (a, b) = position(31_622_777).amounts(dec!(1)).unwrap();
        assert_eq!((a.round_dp(6), b), (dec!(0.5), dec!(0)));
    }
}
