//! Configuration and results of a simulation.

use clmm_lp_domain::value_objects::FeeRate;
use clmm_lp_domain::value_objects::price::Price;
use clmm_lp_domain::value_objects::price_range::PriceRange;
use clmm_lp_domain::value_objects::simulation_result::SimulationResult;
use rust_decimal::Decimal;

const SECONDS_PER_YEAR: f64 = 365.0 * 86_400.0;

/// Configuration for a simulation run. Amounts are in token B, the quote token.
#[derive(Debug, Clone)]
pub struct SimulationConfig {
    /// Initial capital.
    pub initial_capital: Decimal,
    /// Initial price range.
    pub initial_range: PriceRange,
    /// Fee rate of the pool.
    pub fee_rate: FeeRate,
    /// Part of the fees that the protocol keeps (0.13 is 13%).
    pub protocol_fee: Decimal,
    /// Slippage of the swaps needed to rebalance or close (0.001 is 0.1%).
    pub slippage: Decimal,
    /// Transaction cost of each rebalance or close.
    pub rebalance_cost: Decimal,
    /// Step duration in seconds.
    pub step_duration_seconds: u64,
}

impl SimulationConfig {
    /// Creates a new config: 0.3% fee, no protocol fee, 0.1% slippage, a cost of 1 and steps of 1 hour.
    #[must_use]
    pub fn new(initial_capital: Decimal, initial_range: PriceRange) -> Self {
        Self {
            initial_capital,
            initial_range,
            fee_rate: FeeRate::from_bps(30).expect("0.3% is a valid rate"),
            protocol_fee: Decimal::ZERO,
            slippage: Decimal::new(1, 3),
            rebalance_cost: Decimal::ONE,
            step_duration_seconds: 3600,
        }
    }

    /// Sets the fee rate.
    #[must_use]
    pub fn with_fee_rate(mut self, fee_rate: FeeRate) -> Self {
        self.fee_rate = fee_rate;
        self
    }

    /// Sets the part of the fees that the protocol keeps.
    #[must_use]
    pub fn with_protocol_fee(mut self, protocol_fee: Decimal) -> Self {
        self.protocol_fee = protocol_fee;
        self
    }

    /// Sets the slippage of the swaps.
    #[must_use]
    pub fn with_slippage(mut self, slippage: Decimal) -> Self {
        self.slippage = slippage;
        self
    }

    /// Sets the transaction cost of each rebalance.
    #[must_use]
    pub fn with_rebalance_cost(mut self, cost: Decimal) -> Self {
        self.rebalance_cost = cost;
        self
    }

    /// Sets the step duration.
    #[must_use]
    pub fn with_step_duration(mut self, seconds: u64) -> Self {
        self.step_duration_seconds = seconds;
        self
    }

    /// Returns the duration of some steps in years.
    #[must_use]
    pub fn years(&self, steps: u64) -> f64 {
        steps as f64 * self.step_duration_seconds as f64 / SECONDS_PER_YEAR
    }
}

/// Results from a completed simulation. Amounts are in token B.
///
/// `final_value = initial_capital + change of the held tokens + total_il + total_fees - total_rebalance_cost`
#[derive(Debug, Clone)]
pub struct SimulationSummary {
    /// Capital at the start.
    pub initial_capital: Decimal,
    /// Entry price.
    pub entry_price: Price,
    /// Final price.
    pub final_price: Price,
    /// Total steps.
    pub total_steps: u64,
    /// Steps where the position earned fees.
    pub steps_in_range: u64,
    /// Final value, with fees. Frozen if the strategy closed the position.
    pub final_value: Decimal,
    /// Total fees earned. They are not reinvested.
    pub total_fees: Decimal,
    /// Impermanent loss, realized in rebalances or not. Never positive.
    pub total_il: Decimal,
    /// Largest impermanent loss since a rebalance, as a fraction. Never positive.
    pub max_il_pct: Decimal,
    /// Net PnL.
    pub net_pnl: Decimal,
    /// Number of rebalances.
    pub rebalance_count: u32,
    /// Cost of transactions and swaps.
    pub total_rebalance_cost: Decimal,
    /// Largest fall from a peak, as a fraction. Never positive.
    pub max_drawdown_pct: Decimal,
    /// Final value of holding the initial tokens instead.
    pub hodl_value: Decimal,
    /// Performance vs HODL.
    pub vs_hodl: Decimal,
    /// Whether the strategy closed the position before the end.
    pub closed_early: bool,
    /// Return per year, as a fraction, without compounding.
    pub annual_return: Decimal,
    /// Volatility of the return per year. `None` if there is not enough data.
    pub annual_volatility: Option<Decimal>,
}

impl SimulationSummary {
    /// Returns an amount as a fraction of the initial capital.
    #[must_use]
    pub fn per_capital(&self, amount: Decimal) -> Decimal {
        amount
            .checked_div(self.initial_capital)
            .unwrap_or(Decimal::ZERO)
    }

    /// Returns the fraction of time in range.
    #[must_use]
    pub fn time_in_range_pct(&self) -> Decimal {
        Decimal::from(self.steps_in_range)
            .checked_div(Decimal::from(self.total_steps))
            .unwrap_or(Decimal::ZERO)
    }

    /// Returns the metrics used by the objective functions.
    #[must_use]
    pub fn to_result(&self) -> SimulationResult {
        SimulationResult {
            initial_value: self.initial_capital,
            final_position_value: self.final_value,
            total_fees_earned: self.total_fees,
            total_il: self.total_il,
            net_pnl: self.net_pnl,
            max_drawdown: self.max_drawdown_pct,
            time_in_range_percentage: self.time_in_range_pct(),
            annual_return: self.annual_return,
            annual_volatility: self.annual_volatility,
        }
    }
}
