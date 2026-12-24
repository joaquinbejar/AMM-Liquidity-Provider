use clmm_lp_domain::value_objects::simulation_result::SimulationResult;
use rust_decimal::Decimal;
use std::cmp::Ordering;

/// Trait for objective functions.
///
/// Amounts are scored as a fraction of the initial capital. Losses (IL and
/// drawdown) are negative in the results, so they always lower a score.
pub trait ObjectiveFunction {
    /// Evaluates the simulation result and returns a score.
    fn evaluate(&self, result: &SimulationResult) -> Decimal;

    /// Compares two simulation results.
    fn compare(&self, a: &SimulationResult, b: &SimulationResult) -> Ordering {
        self.evaluate(a).cmp(&self.evaluate(b))
    }

    /// Returns the name of the objective function.
    fn name(&self) -> &'static str;
}

/// Objective function to maximize Net PnL.
#[derive(Debug, Clone, Copy, Default)]
pub struct MaximizeNetPnL;

impl ObjectiveFunction for MaximizeNetPnL {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        result.per_capital(result.net_pnl)
    }

    fn name(&self) -> &'static str {
        "MaximizeNetPnL"
    }
}

/// Objective function to maximize Fees.
#[derive(Debug, Clone, Copy, Default)]
pub struct MaximizeFees;

impl ObjectiveFunction for MaximizeFees {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        result.per_capital(result.total_fees_earned)
    }

    fn name(&self) -> &'static str {
        "MaximizeFees"
    }
}

/// Objective function to maximize Sharpe Ratio.
///
/// Results without volatility get the lowest score.
#[derive(Debug, Clone, Copy)]
pub struct MaximizeSharpeRatio {
    /// Annual risk-free rate, as a fraction.
    pub risk_free_rate: Decimal,
}

impl Default for MaximizeSharpeRatio {
    fn default() -> Self {
        Self {
            risk_free_rate: Decimal::ZERO,
        }
    }
}

impl MaximizeSharpeRatio {
    /// Creates a new MaximizeSharpeRatio objective.
    #[must_use]
    pub fn new(risk_free_rate: Decimal) -> Self {
        Self { risk_free_rate }
    }
}

impl ObjectiveFunction for MaximizeSharpeRatio {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        result
            .sharpe_ratio(self.risk_free_rate)
            .unwrap_or(Decimal::MIN)
    }

    fn name(&self) -> &'static str {
        "MaximizeSharpeRatio"
    }
}

/// Objective function to minimize IL while maintaining minimum fees.
#[derive(Debug, Clone, Copy)]
pub struct MinimizeIL {
    /// Minimum acceptable fees, as a fraction of the capital.
    pub min_fees: Decimal,
}

impl Default for MinimizeIL {
    fn default() -> Self {
        Self {
            min_fees: Decimal::ZERO,
        }
    }
}

impl MinimizeIL {
    /// Creates a new MinimizeIL objective.
    #[must_use]
    pub fn new(min_fees: Decimal) -> Self {
        Self { min_fees }
    }
}

impl ObjectiveFunction for MinimizeIL {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        // Penalize if fees are below minimum
        if result.per_capital(result.total_fees_earned) < self.min_fees {
            return Decimal::MIN;
        }

        result.per_capital(result.total_il)
    }

    fn name(&self) -> &'static str {
        "MinimizeIL"
    }
}

/// Objective function to maximize time in range.
#[derive(Debug, Clone, Copy, Default)]
pub struct MaximizeTimeInRange;

impl ObjectiveFunction for MaximizeTimeInRange {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        result.time_in_range_percentage
    }

    fn name(&self) -> &'static str {
        "MaximizeTimeInRange"
    }
}

/// Risk-adjusted return objective (Sortino-like).
#[derive(Debug, Clone, Copy)]
pub struct RiskAdjustedReturn {
    /// Weight for downside risk penalty.
    pub risk_weight: Decimal,
}

impl Default for RiskAdjustedReturn {
    fn default() -> Self {
        Self {
            risk_weight: Decimal::ONE,
        }
    }
}

impl RiskAdjustedReturn {
    /// Creates a new RiskAdjustedReturn objective.
    #[must_use]
    pub fn new(risk_weight: Decimal) -> Self {
        Self { risk_weight }
    }
}

impl ObjectiveFunction for RiskAdjustedReturn {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        result.per_capital(result.net_pnl) + self.risk_weight * result.max_drawdown
    }

    fn name(&self) -> &'static str {
        "RiskAdjustedReturn"
    }
}

/// Composite objective that combines multiple objectives with weights.
#[derive(Debug, Clone)]
pub struct CompositeObjective {
    /// Weights for each component.
    weights: CompositeWeights,
}

/// Weights for composite objective.
#[derive(Debug, Clone)]
pub struct CompositeWeights {
    /// Weight for net PnL.
    pub pnl_weight: Decimal,
    /// Weight for fees.
    pub fees_weight: Decimal,
    /// Weight for IL. Positive penalizes losses.
    pub il_weight: Decimal,
    /// Weight for time in range.
    pub time_in_range_weight: Decimal,
    /// Weight for drawdown. Positive penalizes losses.
    pub drawdown_weight: Decimal,
}

impl Default for CompositeWeights {
    fn default() -> Self {
        Self {
            pnl_weight: Decimal::ONE,
            fees_weight: Decimal::ZERO,
            il_weight: Decimal::new(5, 1),
            time_in_range_weight: Decimal::ZERO,
            drawdown_weight: Decimal::new(3, 1),
        }
    }
}

impl CompositeObjective {
    /// Creates a new composite objective with default weights.
    #[must_use]
    pub fn new() -> Self {
        Self {
            weights: CompositeWeights::default(),
        }
    }

    /// Creates a composite objective with custom weights.
    #[must_use]
    pub fn with_weights(weights: CompositeWeights) -> Self {
        Self { weights }
    }
}

impl Default for CompositeObjective {
    fn default() -> Self {
        Self::new()
    }
}

impl ObjectiveFunction for CompositeObjective {
    fn evaluate(&self, result: &SimulationResult) -> Decimal {
        let w = &self.weights;

        w.pnl_weight * result.per_capital(result.net_pnl)
            + w.fees_weight * result.per_capital(result.total_fees_earned)
            + w.il_weight * result.per_capital(result.total_il)
            + w.time_in_range_weight * result.time_in_range_percentage
            + w.drawdown_weight * result.max_drawdown
    }

    fn name(&self) -> &'static str {
        "CompositeObjective"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn result() -> SimulationResult {
        SimulationResult {
            initial_value: dec!(1000),
            final_position_value: dec!(1030),
            total_fees_earned: dec!(50),
            total_il: dec!(-20),
            net_pnl: dec!(30),
            max_drawdown: dec!(-0.1),
            time_in_range_percentage: dec!(0.75),
            annual_return: dec!(0.36),
            annual_volatility: Some(dec!(0.2)),
        }
    }

    #[test]
    fn scores_are_fractions_of_the_capital() {
        let result = result();
        assert_eq!(MaximizeNetPnL.evaluate(&result), dec!(0.03));
        assert_eq!(MaximizeFees.evaluate(&result), dec!(0.05));
        assert_eq!(MaximizeTimeInRange.evaluate(&result), dec!(0.75));
        assert_eq!(MinimizeIL::default().evaluate(&result), dec!(-0.02));
        assert_eq!(
            RiskAdjustedReturn::new(dec!(2)).evaluate(&result),
            dec!(-0.17)
        );
        // 0.03 - 0.5 * 0.02 - 0.3 * 0.1
        assert_eq!(CompositeObjective::new().evaluate(&result), dec!(-0.01));
    }

    #[test]
    fn a_larger_loss_always_scores_less() {
        let better = result();
        let worse = SimulationResult {
            total_il: dec!(-40),
            max_drawdown: dec!(-0.3),
            ..result()
        };
        let objectives: [&dyn ObjectiveFunction; 3] = [
            &MinimizeIL::default(),
            &RiskAdjustedReturn::default(),
            &CompositeObjective::new(),
        ];
        for objective in objectives {
            let order = objective.compare(&better, &worse);
            assert_eq!(order, Ordering::Greater, "{}", objective.name());
        }
    }

    #[test]
    fn sharpe_needs_volatility() {
        let objective = MaximizeSharpeRatio::new(dec!(0.06));
        assert_eq!(objective.evaluate(&result()), dec!(1.5));

        let flat = SimulationResult {
            annual_volatility: None,
            ..result()
        };
        assert_eq!(objective.evaluate(&flat), Decimal::MIN);
    }

    #[test]
    fn minimum_fees_discard_a_result() {
        assert_eq!(
            MinimizeIL::new(dec!(0.06)).evaluate(&result()),
            Decimal::MIN
        );
    }
}
