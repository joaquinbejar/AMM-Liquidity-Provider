use crate::constraints::PositionConstraints;
use crate::market::Market;
use crate::objective::ObjectiveFunction;
use clmm_lp_domain::value_objects::price_range::PriceRange;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use std::cmp::Reverse;

/// Optimizer for finding the best price range.
#[derive(Debug, Clone)]
pub struct RangeOptimizer {
    /// Widths to try, as a fraction of the price (0.10 is ±5%).
    pub widths: Vec<Decimal>,
    /// Limits for the range and its results.
    pub constraints: PositionConstraints,
}

/// A range with its simulated results.
#[derive(Debug, Clone)]
pub struct RangeCandidate {
    /// Width as a fraction of the price.
    pub width: Decimal,
    /// Price range.
    pub range: PriceRange,
    /// Results over all the price paths.
    pub result: AggregateResult,
    /// Score of the objective function.
    pub score: Decimal,
}

impl Default for RangeOptimizer {
    fn default() -> Self {
        Self {
            widths: [1, 2, 5, 10, 20, 30, 50, 100]
                .map(|percent| Decimal::new(percent, 2))
                .to_vec(),
            constraints: PositionConstraints::default(),
        }
    }
}

impl RangeOptimizer {
    /// Simulates each width without rebalancing, and returns those that meet
    /// the constraints, best first. The range of `config` is not used.
    ///
    /// # Errors
    /// Returns an error if the capital is out of bounds or a simulation fails.
    pub fn optimize(
        &self,
        market: &Market<'_>,
        config: &SimulationConfig,
        objective: &dyn ObjectiveFunction,
    ) -> Result<Vec<RangeCandidate>, SimulationError> {
        if !self.constraints.is_valid_capital(config.initial_capital) {
            return Err(SimulationError::Invalid("Capital out of bounds"));
        }

        let mut candidates = Vec::new();
        for &width in &self.widths {
            if !self.constraints.is_valid_range_width(width) {
                continue;
            }
            let result = market.simulate(config, width, &StaticRange)?;
            if self.constraints.accepts(&result) {
                candidates.push(RangeCandidate {
                    width,
                    range: market.range(width),
                    score: objective.evaluate(&result.mean),
                    result,
                });
            }
        }

        candidates.sort_by_key(|c| Reverse(c.score));
        Ok(candidates)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::objective::{MaximizeFees, MaximizeNetPnL, MaximizeSharpeRatio, MinimizeIL};
    use clmm_lp_domain::value_objects::price::Price;
    use rust_decimal_macros::dec;

    pub(crate) fn paths(volatility: f64) -> MonteCarlo {
        let model = GeometricBrownianMotion {
            initial_price: dec!(100),
            drift: 0.0,
            volatility,
            time_step: 1.0 / 365.0,
        };
        MonteCarlo::new(&model, 30, 40, 1)
    }

    pub(crate) fn config() -> SimulationConfig {
        // The optimizers replace the range
        let range = PriceRange::new(Price::new(dec!(0)), Price::new(dec!(0)));
        SimulationConfig::new(dec!(1000), range).with_step_duration(86_400)
    }

    fn optimize(
        volatility: f64,
        volume: Decimal,
        objective: &dyn ObjectiveFunction,
    ) -> Vec<RangeCandidate> {
        let optimizer = RangeOptimizer {
            constraints: PositionConstraints::default()
                .with_max_il(dec!(1))
                .with_min_time_in_range(dec!(0)),
            ..Default::default()
        };
        let market = Market {
            price: dec!(100),
            paths: &paths(volatility),
            volume: &ConstantVolume(volume),
            liquidity: &ConstantLiquidity(dec!(10_000)),
        };
        optimizer.optimize(&market, &config(), objective).unwrap()
    }

    #[test]
    fn candidates_are_ranked_by_the_objective() {
        let candidates = optimize(0.5, dec!(10_000), &MaximizeSharpeRatio::default());

        assert_eq!(candidates.len(), 8);
        assert!(candidates.windows(2).all(|w| w[0].score >= w[1].score));
    }

    #[test]
    fn a_calm_market_prefers_narrower_ranges() {
        let calm = optimize(0.05, dec!(100_000), &MaximizeNetPnL);
        let wild = optimize(1.5, dec!(100_000), &MaximizeNetPnL);
        assert!(calm[0].width < wild[0].width);
    }

    #[test]
    fn less_loss_means_a_wider_range() {
        let candidates = optimize(0.5, dec!(10_000), &MinimizeIL::default());
        assert_eq!(candidates[0].width, dec!(1));
        assert!(candidates[0].result.mean.total_il <= Decimal::ZERO);
    }

    #[test]
    fn constraints_discard_candidates() {
        let market = Market {
            price: dec!(100),
            paths: &paths(0.8),
            volume: &ConstantVolume(dec!(10_000)),
            liquidity: &ConstantLiquidity(dec!(10_000)),
        };
        let optimizer = RangeOptimizer {
            constraints: PositionConstraints::default().with_min_time_in_range(dec!(0.8)),
            ..Default::default()
        };

        let candidates = optimizer
            .optimize(&market, &config(), &MaximizeFees)
            .unwrap();

        assert!(!candidates.is_empty() && candidates.len() < 8);
        assert!(
            candidates
                .iter()
                .all(|c| c.result.mean.time_in_range_percentage >= dec!(0.8))
        );

        let mut poor = config();
        poor.initial_capital = dec!(1);
        assert!(optimizer.optimize(&market, &poor, &MaximizeFees).is_err());
    }
}
