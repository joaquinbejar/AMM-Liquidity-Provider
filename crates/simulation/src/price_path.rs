use clmm_lp_domain::value_objects::price::Price;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand_distr::{Distribution, StandardNormal};
use rust_decimal::Decimal;
use rust_decimal::prelude::*;

/// Geometric Brownian Motion price path generator.
#[derive(Debug, Clone)]
pub struct GeometricBrownianMotion {
    /// The initial price.
    pub initial_price: Decimal,
    /// Annualized drift (mu).
    pub drift: f64,
    /// Annualized volatility (sigma).
    pub volatility: f64,
    /// Time step in years (dt), e.g. 1/365 for daily.
    pub time_step: f64,
}

impl GeometricBrownianMotion {
    /// Generates the initial price and one more per step. The same seed gives the same path.
    #[must_use]
    pub fn generate(&self, steps: usize, seed: u64) -> Vec<Price> {
        let mut rng = StdRng::seed_from_u64(seed);
        let drift = (self.drift - 0.5 * self.volatility.powi(2)) * self.time_step;
        let volatility = self.volatility * self.time_step.sqrt();

        let mut current = self.initial_price.to_f64().unwrap_or(0.0);
        let mut prices = Vec::with_capacity(steps + 1);
        prices.push(Price::new(self.initial_price));

        for _ in 0..steps {
            let z: f64 = StandardNormal.sample(&mut rng);
            current *= (drift + volatility * z).exp();
            // Zero if it does not fit: the simulation rejects it
            prices.push(Price::new(Decimal::from_f64(current).unwrap_or_default()));
        }

        prices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_depend_only_on_the_seed() {
        let model = GeometricBrownianMotion {
            initial_price: Decimal::from(100),
            drift: 0.0,
            volatility: 0.5,
            time_step: 1.0 / 365.0,
        };

        let path = model.generate(30, 7);

        assert_eq!(path.len(), 31);
        assert_eq!(path, model.generate(30, 7));
        assert_ne!(path, model.generate(30, 8));
    }
}
