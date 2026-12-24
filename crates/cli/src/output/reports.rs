//! Report structures for CLI output.
//!
//! Amounts are in token B, and rates are fractions (0.01 is 1%).

use super::{Document, Section};
use rust_decimal::Decimal;
use serde::Serialize;

/// Results of a backtest.
#[derive(Debug, Clone, Serialize)]
pub struct BacktestReport {
    /// Pool address.
    pub pool: String,
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// Hours of history.
    pub hours: u64,
    /// Entry price.
    pub entry_price: Decimal,
    /// Final price.
    pub final_price: Decimal,
    /// Initial lower bound.
    pub range_lower: Decimal,
    /// Initial upper bound.
    pub range_upper: Decimal,
    /// Strategy used.
    pub strategy: String,
    /// Initial capital.
    pub initial_capital: Decimal,
    /// Final value, with fees.
    pub final_value: Decimal,
    /// Net PnL.
    pub net_pnl: Decimal,
    /// Net PnL as a fraction of the capital.
    pub net_return: Decimal,
    /// Fees earned.
    pub fees: Decimal,
    /// Impermanent loss. Never positive.
    pub impermanent_loss: Decimal,
    /// Final value of holding the initial tokens.
    pub hodl_value: Decimal,
    /// Difference with holding.
    pub vs_hodl: Decimal,
    /// Fraction of the time in range.
    pub time_in_range: Decimal,
    /// Largest fall from a peak. Never positive.
    pub max_drawdown: Decimal,
    /// Number of rebalances.
    pub rebalances: u32,
    /// Cost of the rebalances.
    pub rebalance_cost: Decimal,
    /// Annual Sharpe ratio, if there is volatility.
    pub sharpe_ratio: Option<Decimal>,
    /// Assumptions behind the numbers.
    pub assumptions: Vec<String>,
}

impl BacktestReport {
    /// Returns the content to show.
    pub fn document(&self) -> Document {
        let amount = |value: Decimal| format!("{value:.2} {}", self.symbol_b);
        let signed = |value: Decimal| format!("{value:+.2} {}", self.symbol_b);
        let price_change = (self.final_price - self.entry_price) / self.entry_price;

        Document {
            title: format!("Backtest of {}/{}", self.symbol_a, self.symbol_b),
            sections: vec![
                Section::values(
                    "Position",
                    [
                        ("Pool", self.pool.clone()),
                        ("Period", format!("{:.1} days", self.hours as f64 / 24.0)),
                        ("Strategy", self.strategy.clone()),
                        (
                            "Range",
                            format!("{} - {}", price(self.range_lower), price(self.range_upper)),
                        ),
                        ("Entry price", price(self.entry_price)),
                        (
                            "Final price",
                            format!("{} ({})", price(self.final_price), percent(price_change)),
                        ),
                        ("Capital", amount(self.initial_capital)),
                    ],
                ),
                Section::values(
                    "Performance",
                    [
                        ("Final value", amount(self.final_value)),
                        (
                            "Net PnL",
                            format!("{} ({})", signed(self.net_pnl), percent(self.net_return)),
                        ),
                        ("Fees earned", amount(self.fees)),
                        ("Impermanent loss", amount(self.impermanent_loss)),
                        ("Value of holding", amount(self.hodl_value)),
                        ("Difference with holding", signed(self.vs_hodl)),
                    ],
                ),
                Section::values(
                    "Risk",
                    [
                        (
                            "Time in range",
                            format!("{:.1}%", hundred(self.time_in_range)),
                        ),
                        ("Largest fall", percent(self.max_drawdown)),
                        (
                            "Rebalances",
                            format!(
                                "{} (cost: {})",
                                self.rebalances,
                                amount(self.rebalance_cost)
                            ),
                        ),
                        ("Sharpe ratio", optional(self.sharpe_ratio)),
                    ],
                ),
            ],
            notes: self.assumptions.clone(),
        }
    }
}

/// Results of an optimization.
#[derive(Debug, Clone, Serialize)]
pub struct OptimizationReport {
    /// Pool address.
    pub pool: String,
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// Current price.
    pub current_price: Decimal,
    /// Annual volatility.
    pub volatility: Decimal,
    /// Mean volume per hour.
    pub hourly_volume: Decimal,
    /// Capital.
    pub capital: Decimal,
    /// Days simulated.
    pub horizon_days: u64,
    /// Objective function.
    pub objective: String,
    /// Ranges, best first.
    pub ranges: Vec<RangeRow>,
    /// Strategies for the best range, best first.
    pub strategies: Vec<StrategyRow>,
    /// Assumptions behind the numbers.
    pub assumptions: Vec<String>,
}

/// Expected results of a range without rebalancing.
#[derive(Debug, Clone, Serialize)]
pub struct RangeRow {
    /// Total width, as a fraction of the price.
    pub width: Decimal,
    /// Lower bound.
    pub lower: Decimal,
    /// Upper bound.
    pub upper: Decimal,
    /// Mean fees.
    pub fees: Decimal,
    /// Mean impermanent loss. Never positive.
    pub impermanent_loss: Decimal,
    /// Mean net PnL.
    pub net_pnl: Decimal,
    /// Net PnL of the worst 5% of the cases.
    pub worst_net_pnl: Decimal,
    /// Mean fraction of the time in range.
    pub time_in_range: Decimal,
    /// Annual Sharpe ratio.
    pub sharpe_ratio: Option<Decimal>,
}

/// Expected results of a strategy.
#[derive(Debug, Clone, Serialize)]
pub struct StrategyRow {
    /// Strategy and parameters.
    pub strategy: String,
    /// Mean number of rebalances.
    pub rebalances: Decimal,
    /// Mean cost of the rebalances.
    pub cost: Decimal,
    /// Mean fees.
    pub fees: Decimal,
    /// Mean net PnL.
    pub net_pnl: Decimal,
    /// Net PnL of the worst 5% of the cases.
    pub worst_net_pnl: Decimal,
}

impl OptimizationReport {
    /// Returns the content to show.
    pub fn document(&self) -> Document {
        let header = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();

        let mut ranges = vec![header(&[
            "Width", "Range", "Fees", "IL", "PnL", "Worst 5%", "In range", "Sharpe",
        ])];
        ranges.extend(self.ranges.iter().map(|r| {
            vec![
                format!("±{}%", (hundred(r.width) / Decimal::TWO).normalize()),
                format!("{} - {}", price(r.lower), price(r.upper)),
                format!("{:.2}", r.fees),
                format!("{:.2}", r.impermanent_loss),
                format!("{:+.2}", r.net_pnl),
                format!("{:+.2}", r.worst_net_pnl),
                format!("{:.0}%", hundred(r.time_in_range)),
                optional(r.sharpe_ratio),
            ]
        }));

        let mut strategies = vec![header(&[
            "Strategy",
            "Rebalances",
            "Cost",
            "Fees",
            "PnL",
            "Worst 5%",
        ])];
        strategies.extend(self.strategies.iter().map(|s| {
            vec![
                s.strategy.clone(),
                format!("{:.1}", s.rebalances),
                format!("{:.2}", s.cost),
                format!("{:.2}", s.fees),
                format!("{:+.2}", s.net_pnl),
                format!("{:+.2}", s.worst_net_pnl),
            ]
        }));

        Document {
            title: format!("Optimization of {}/{}", self.symbol_a, self.symbol_b),
            sections: vec![
                Section::values(
                    "Market",
                    [
                        ("Pool", self.pool.clone()),
                        ("Current price", price(self.current_price)),
                        (
                            "Annual volatility",
                            format!("{:.1}%", hundred(self.volatility)),
                        ),
                        (
                            "Volume per hour",
                            format!("{:.0} {}", self.hourly_volume, self.symbol_b),
                        ),
                        ("Capital", format!("{:.2} {}", self.capital, self.symbol_b)),
                        ("Horizon", format!("{} days", self.horizon_days)),
                        ("Objective", self.objective.clone()),
                    ],
                ),
                Section {
                    title: format!("Ranges without rebalancing, best first ({})", self.symbol_b),
                    rows: ranges,
                },
                Section {
                    title: format!("Strategies for the best range ({})", self.symbol_b),
                    rows: strategies,
                },
            ],
            notes: self.assumptions.clone(),
        }
    }
}

fn hundred(fraction: Decimal) -> Decimal {
    fraction * Decimal::ONE_HUNDRED
}

fn percent(fraction: Decimal) -> String {
    format!("{:+.2}%", hundred(fraction))
}

fn optional(value: Option<Decimal>) -> String {
    value.map_or_else(|| "n/a".to_string(), |v| format!("{v:.2}"))
}

/// Shows a price with 6 significant digits, whatever its size.
fn price(value: Decimal) -> String {
    value
        .round_sf(6)
        .map_or_else(|| value.to_string(), |v| v.normalize().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn small_prices_keep_their_digits() {
        assert_eq!(price(dec!(0.0000123456789)), "0.0000123457");
        assert_eq!(price(dec!(59.123456)), "59.1235");
    }
}
