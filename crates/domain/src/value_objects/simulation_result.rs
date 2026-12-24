use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Result of a simulation run. Amounts are in token B, the quote token.
///
/// Losses are negative everywhere: `total_il` and `max_drawdown` are never positive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationResult {
    /// Capital at the start.
    pub initial_value: Decimal,

    /// Final value of the position, with fees.
    pub final_position_value: Decimal,

    /// Total fees earned.
    pub total_fees_earned: Decimal,

    /// Total impermanent loss, never positive.
    pub total_il: Decimal,

    /// Final value minus the initial capital.
    pub net_pnl: Decimal,

    /// Largest fall from a peak, as a fraction. Never positive (-0.1 is a 10% fall).
    pub max_drawdown: Decimal,

    /// The fraction of time the price remained within the range.
    /// A value of 1.0 represents 100%, while 0.5 represents 50%.
    pub time_in_range_percentage: Decimal,

    /// Return per year, as a fraction, without compounding.
    pub annual_return: Decimal,

    /// Volatility of the return per year. `None` if there is not enough data.
    pub annual_volatility: Option<Decimal>,
}

impl SimulationResult {
    /// Returns an amount as a fraction of the initial capital.
    #[must_use]
    pub fn per_capital(&self, amount: Decimal) -> Decimal {
        amount
            .checked_div(self.initial_value)
            .unwrap_or(Decimal::ZERO)
    }

    /// Returns the annual Sharpe ratio. `None` without a volatility.
    #[must_use]
    pub fn sharpe_ratio(&self, risk_free_rate: Decimal) -> Option<Decimal> {
        (self.annual_return - risk_free_rate).checked_div(self.annual_volatility?)
    }
}
