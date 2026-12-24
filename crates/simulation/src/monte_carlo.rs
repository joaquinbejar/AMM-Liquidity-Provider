use crate::engine::{SimulationError, simulate, standard_deviation};
use crate::liquidity::LiquidityModel;
use crate::price_path::GeometricBrownianMotion;
use crate::state::SimulationConfig;
use crate::strategies::RebalanceStrategy;
use crate::volume::VolumeModel;
use clmm_lp_domain::value_objects::price::Price;
use clmm_lp_domain::value_objects::simulation_result::SimulationResult;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};

/// Set of random price paths.
///
/// Candidates must be compared over the same paths. With different ones, luck
/// weighs more than the candidate.
#[derive(Debug, Clone)]
pub struct MonteCarlo {
    paths: Vec<Vec<Price>>,
}

/// Result of a Monte Carlo simulation.
#[derive(Debug, Clone)]
pub struct AggregateResult {
    /// Mean of each metric. The volatility is the one of the final return.
    pub mean: SimulationResult,
    /// Median net PnL.
    pub median_net_pnl: Decimal,
    /// Net PnL at the 5th percentile (Value at Risk, 95%).
    pub var_95_net_pnl: Decimal,
    /// Mean number of rebalances.
    pub mean_rebalances: Decimal,
    /// Mean cost of the rebalances.
    pub mean_rebalance_cost: Decimal,
}

impl MonteCarlo {
    /// Generates the price paths. The same seed gives the same paths.
    #[must_use]
    pub fn new(
        model: &GeometricBrownianMotion,
        steps: usize,
        iterations: usize,
        seed: u64,
    ) -> Self {
        let paths = (0..iterations as u64)
            .map(|i| model.generate(steps, seed.wrapping_add(i)))
            .collect();
        Self { paths }
    }

    /// Simulates a position over every path.
    ///
    /// # Errors
    /// Returns an error if there are no paths or a simulation fails.
    pub fn run<V, L>(
        &self,
        config: &SimulationConfig,
        volume: &V,
        liquidity: &L,
        strategy: &dyn RebalanceStrategy,
    ) -> Result<AggregateResult, SimulationError>
    where
        V: VolumeModel + ?Sized,
        L: LiquidityModel + ?Sized,
    {
        let runs = self
            .paths
            .iter()
            .map(|prices| Ok(simulate(config, prices, volume, liquidity, strategy)?.summary))
            .collect::<Result<Vec<_>, SimulationError>>()?;
        let steps = runs
            .first()
            .ok_or(SimulationError::NotEnoughPrices)?
            .total_steps;

        let count = Decimal::from(runs.len());
        let mean = |f: &dyn Fn(&crate::state::SimulationSummary) -> Decimal| {
            runs.iter().map(f).sum::<Decimal>() / count
        };

        let mut pnls: Vec<Decimal> = runs.iter().map(|r| r.net_pnl).collect();
        pnls.sort();

        let returns: Vec<f64> = runs
            .iter()
            .filter_map(|r| r.per_capital(r.net_pnl).to_f64())
            .collect();
        let annual_volatility = standard_deviation(&returns)
            .and_then(|d| Decimal::from_f64(d / config.years(steps).sqrt()))
            .filter(|v| *v > Decimal::ZERO);

        Ok(AggregateResult {
            mean: SimulationResult {
                initial_value: config.initial_capital,
                final_position_value: mean(&|r| r.final_value),
                total_fees_earned: mean(&|r| r.total_fees),
                total_il: mean(&|r| r.total_il),
                net_pnl: mean(&|r| r.net_pnl),
                max_drawdown: mean(&|r| r.max_drawdown_pct),
                time_in_range_percentage: mean(&|r| r.time_in_range_pct()),
                annual_return: mean(&|r| r.annual_return),
                annual_volatility,
            },
            median_net_pnl: pnls[pnls.len() / 2],
            var_95_net_pnl: pnls[pnls.len() / 20],
            mean_rebalances: mean(&|r| Decimal::from(r.rebalance_count)),
            mean_rebalance_cost: mean(&|r| r.total_rebalance_cost),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liquidity::ConstantLiquidity;
    use crate::strategies::StaticRange;
    use crate::volume::ConstantVolume;
    use clmm_lp_domain::value_objects::price_range::PriceRange;
    use rust_decimal_macros::dec;

    #[test]
    fn results_are_reproducible_and_consistent() {
        let model = GeometricBrownianMotion {
            initial_price: dec!(100),
            drift: 0.0,
            volatility: 0.8,
            time_step: 1.0 / 365.0,
        };
        let range = PriceRange::new(Price::new(dec!(80)), Price::new(dec!(125)));
        let config = SimulationConfig::new(dec!(1000), range).with_step_duration(86_400);
        let run = || {
            MonteCarlo::new(&model, 30, 50, 1)
                .run(
                    &config,
                    &ConstantVolume(dec!(1000)),
                    &ConstantLiquidity(dec!(10_000)),
                    &StaticRange,
                )
                .unwrap()
        };

        let result = run();

        assert_eq!(result.mean.net_pnl, run().mean.net_pnl);
        assert!(result.var_95_net_pnl < result.median_net_pnl);
        assert!(result.mean.total_il < Decimal::ZERO);
        assert!(result.mean.max_drawdown < Decimal::ZERO);
        assert!(result.mean.sharpe_ratio(Decimal::ZERO).is_some());
    }

    #[test]
    fn no_iterations_is_an_error() {
        let model = GeometricBrownianMotion {
            initial_price: dec!(100),
            drift: 0.0,
            volatility: 0.5,
            time_step: 0.01,
        };
        let range = PriceRange::new(Price::new(dec!(80)), Price::new(dec!(125)));
        let result = MonteCarlo::new(&model, 10, 0, 1).run(
            &SimulationConfig::new(dec!(1000), range),
            &ConstantVolume(dec!(0)),
            &ConstantLiquidity(dec!(1)),
            &StaticRange,
        );
        assert!(result.is_err());
    }
}
