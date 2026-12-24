use crate::constraints::OptimizationConstraints;
use crate::market::Market;
use crate::objective::ObjectiveFunction;
use crate::strategy_choice::StrategyChoice;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use std::cmp::Reverse;

/// Optimizer for finding the best rebalancing strategy for a range width.
#[derive(Debug, Clone)]
pub struct ParameterOptimizer {
    /// Strategies to try.
    pub strategies: Vec<StrategyChoice>,
    /// Limits for the strategies and their results.
    pub constraints: OptimizationConstraints,
}

/// A strategy with its simulated results.
#[derive(Debug, Clone)]
pub struct StrategyCandidate {
    /// Strategy and parameters.
    pub strategy: StrategyChoice,
    /// Results over all the price paths.
    pub result: AggregateResult,
    /// Score of the objective function.
    pub score: Decimal,
}

impl Default for ParameterOptimizer {
    fn default() -> Self {
        let percent = |value| Decimal::new(value, 2);
        let mut strategies = vec![StrategyChoice::Static];
        strategies
            .extend([1, 6, 12, 24, 72, 168].map(|interval| StrategyChoice::Periodic { interval }));
        strategies.extend([2, 5, 10, 20].map(|value| StrategyChoice::Threshold {
            threshold: percent(value),
        }));
        strategies.extend([1, 2, 5, 10].map(|value| StrategyChoice::ILLimit {
            max_il: percent(value),
        }));
        Self {
            strategies,
            constraints: OptimizationConstraints::default(),
        }
    }
}

impl ParameterOptimizer {
    /// Simulates each strategy, and returns those that meet the constraints,
    /// best first. The range of `config` is not used.
    ///
    /// # Errors
    /// Returns an error if a simulation fails.
    pub fn optimize(
        &self,
        market: &Market<'_>,
        config: &SimulationConfig,
        range_width: Decimal,
        objective: &dyn ObjectiveFunction,
    ) -> Result<Vec<StrategyCandidate>, SimulationError> {
        let limits = &self.constraints.rebalance;
        let mut candidates = Vec::new();

        for &strategy in &self.strategies {
            let valid = match strategy {
                StrategyChoice::Static => true,
                StrategyChoice::Periodic { interval } => limits.is_valid_interval(interval),
                StrategyChoice::Threshold { threshold } => {
                    limits.is_valid_price_threshold(threshold)
                }
                StrategyChoice::ILLimit { max_il } => limits.is_valid_il_threshold(max_il),
            };
            if !valid {
                continue;
            }

            let result = market.simulate(config, range_width, &*strategy.build(range_width))?;
            let few_rebalances = limits
                .max_rebalances
                .is_none_or(|max| result.mean_rebalances <= Decimal::from(max));
            if few_rebalances && self.constraints.position.accepts(&result) {
                candidates.push(StrategyCandidate {
                    strategy,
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
mod tests {
    use super::*;
    use crate::constraints::{PositionConstraints, RebalanceConstraints};
    use crate::objective::{MaximizeNetPnL, MaximizeTimeInRange};
    use crate::range_optimizer::tests::{config, paths};
    use rust_decimal_macros::dec;

    fn optimize(
        cost: Decimal,
        max_rebalances: Option<u32>,
        objective: &dyn ObjectiveFunction,
    ) -> Vec<StrategyCandidate> {
        let optimizer = ParameterOptimizer {
            constraints: OptimizationConstraints {
                position: PositionConstraints {
                    max_tx_cost_ratio: dec!(10),
                    ..PositionConstraints::default()
                        .with_max_il(dec!(10))
                        .with_min_time_in_range(dec!(0))
                },
                rebalance: RebalanceConstraints {
                    max_rebalances,
                    ..Default::default()
                },
            },
            ..Default::default()
        };
        let market = Market {
            price: dec!(100),
            paths: &paths(0.8),
            volume: &ConstantVolume(dec!(1000)),
            liquidity: &ConstantLiquidity(dec!(10_000)),
        };
        optimizer
            .optimize(
                &market,
                &config().with_rebalance_cost(cost),
                dec!(0.1),
                objective,
            )
            .unwrap()
    }

    #[test]
    fn expensive_rebalances_favor_not_rebalancing() {
        let candidates = optimize(dec!(50), None, &MaximizeNetPnL);
        assert_eq!(candidates[0].strategy, StrategyChoice::Static);
    }

    #[test]
    fn rebalancing_increases_the_time_in_range() {
        let candidates = optimize(dec!(0), None, &MaximizeTimeInRange);
        assert_ne!(candidates[0].strategy, StrategyChoice::Static);
        assert!(candidates[0].result.mean_rebalances > Decimal::ONE);
    }

    #[test]
    fn the_number_of_rebalances_can_be_limited() {
        let candidates = optimize(dec!(0), Some(0), &MaximizeNetPnL);
        assert!(!candidates.is_empty());
        assert!(
            candidates
                .iter()
                .all(|c| c.result.mean_rebalances == Decimal::ZERO)
        );
    }
}
