//! Simulation engine.
//!
//! It follows the real token amounts of the position: its value is the tokens
//! at the current price plus the fees.
//!
//! Assumptions:
//! - The position does not move the price, and its liquidity adds to the pool's.
//! - A step earns fees if its final price is in range.
//! - Fees are valued in token B when they are earned, and are not reinvested.
//! - Entering the first position has no cost.

use crate::event::{EventLog, SimulationEvent};
use crate::liquidity::LiquidityModel;
use crate::state::{SimulationConfig, SimulationSummary};
use crate::strategies::{RebalanceAction, RebalanceReason, RebalanceStrategy, StrategyContext};
use crate::volume::VolumeModel;
use clmm_lp_domain::math::range_position::{RangePosition, value_of};
use clmm_lp_domain::value_objects::price::Price;
use clmm_lp_domain::value_objects::price_range::PriceRange;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use thiserror::Error;

/// Error of a simulation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SimulationError {
    /// There are not enough prices.
    #[error("a simulation needs at least two prices")]
    NotEnoughPrices,
    /// A range, price or amount is not valid.
    #[error("invalid simulation input: {0}")]
    Invalid(&'static str),
}

impl From<&'static str> for SimulationError {
    fn from(reason: &'static str) -> Self {
        Self::Invalid(reason)
    }
}

/// Full result of a simulation. The histories have one value per price.
#[derive(Debug, Clone)]
pub struct SimulationOutcome {
    /// Summary of the simulation.
    pub summary: SimulationSummary,
    /// What happened during the simulation.
    pub events: Vec<SimulationEvent>,
    /// Net PnL.
    pub pnl_history: Vec<Decimal>,
    /// Accumulated impermanent loss.
    pub il_history: Vec<Decimal>,
    /// Accumulated fees.
    pub fee_history: Vec<Decimal>,
    /// Ranges, with the step where each one starts.
    pub range_history: Vec<(u64, PriceRange)>,
}

/// An open position and the tokens it started with.
struct OpenPosition {
    range: PriceRange,
    position: RangePosition,
    entry_price: Price,
    entry_amounts: (Decimal, Decimal),
}

impl OpenPosition {
    fn new(range: PriceRange, price: Price, value: Decimal) -> Result<Self, SimulationError> {
        let position = RangePosition::open(&range, price.value, value)?;
        Ok(Self {
            entry_amounts: position.amounts(price.value)?,
            range,
            position,
            entry_price: price,
        })
    }

    /// Returns the impermanent loss, as an amount and as a fraction of the held tokens.
    fn impermanent_loss(&self, price: Price) -> Result<(Decimal, Decimal), SimulationError> {
        let held = value_of(self.entry_amounts, price.value)?;
        // The minimum only removes rounding dust
        let loss = (self.position.value(price.value)? - held).min(Decimal::ZERO);
        Ok((loss, loss.checked_div(held).unwrap_or(Decimal::ZERO)))
    }
}

/// Simulates a position over a price path.
///
/// `prices[0]` is the entry price, and `volume` is asked for each later step.
///
/// # Errors
/// Returns an error if there are less than two prices, or a price or range is not valid.
pub fn simulate<V, L>(
    config: &SimulationConfig,
    prices: &[Price],
    volume: &V,
    liquidity: &L,
    strategy: &dyn RebalanceStrategy,
) -> Result<SimulationOutcome, SimulationError>
where
    V: VolumeModel + ?Sized,
    L: LiquidityModel + ?Sized,
{
    let (&entry_price, &final_price) = match prices {
        [first, .., last] => (first, last),
        _ => return Err(SimulationError::NotEnoughPrices),
    };
    if config.initial_capital <= Decimal::ZERO {
        return Err(SimulationError::Invalid("Capital must be positive"));
    }

    let first = OpenPosition::new(
        config.initial_range.clone(),
        entry_price,
        config.initial_capital,
    )?;
    let hodl_value = value_of(first.entry_amounts, final_price.value)?;

    let lp_fee_rate = config.fee_rate.as_decimal() * (Decimal::ONE - config.protocol_fee);
    let swap_cost_rate = config.fee_rate.as_decimal() + config.slippage;

    let mut events = EventLog::new();
    events.record(SimulationEvent::position_opened(
        0,
        entry_price,
        config.initial_capital,
        first.range.clone(),
    ));

    let mut range_history = vec![(0, first.range.clone())];
    let mut was_in_range = first.range.contains(entry_price);
    let mut open = Some(first);
    let mut cash = Decimal::ZERO;
    let mut fees = Decimal::ZERO;
    let mut collected_fees = Decimal::ZERO;
    let mut realized_il = Decimal::ZERO;
    let mut max_il_pct = Decimal::ZERO;
    let mut rebalance_count = 0;
    let mut costs = Decimal::ZERO;
    let mut steps_in_range = 0;
    let mut steps_since_rebalance = 0;

    let mut values = Vec::with_capacity(prices.len());
    let mut il_history = Vec::with_capacity(prices.len());
    let mut fee_history = Vec::with_capacity(prices.len());

    for (step, &price) in prices.iter().enumerate() {
        if price.value <= Decimal::ZERO {
            return Err(SimulationError::Invalid("Price must be positive"));
        }
        let step_number = step as u64;

        // The entry has already happened at step 0
        if step > 0
            && let Some(current) = &open
        {
            steps_since_rebalance += 1;
            let in_range = current.range.contains(price);
            if in_range {
                steps_in_range += 1;
                let own = current.position.liquidity();
                let share = own
                    .checked_div(own + liquidity.liquidity(step, price.value))
                    .unwrap_or(Decimal::ZERO);
                fees += volume.volume(step) * lp_fee_rate * share;
            }
            if in_range != was_in_range {
                let event = if in_range {
                    SimulationEvent::back_in_range
                } else {
                    SimulationEvent::out_of_range
                };
                events.record(event(step_number, price, current.range.clone()));
                was_in_range = in_range;
            }

            let (il, il_pct) = current.impermanent_loss(price)?;
            max_il_pct = max_il_pct.min(il_pct);

            let (amount_a, _) = current.position.amounts(price.value)?;
            let value = current.position.value(price.value)?;
            let action = strategy.evaluate(&StrategyContext {
                current_price: price,
                current_range: current.range.clone(),
                entry_price: current.entry_price,
                steps_since_open: step_number,
                steps_since_rebalance,
                current_il_pct: il_pct,
                total_fees_earned: fees,
                net_pnl: value + fees - config.initial_capital,
            });

            match action {
                RebalanceAction::Hold => {}
                RebalanceAction::Rebalance { new_range, reason } => {
                    let (target_a, _) = RangePosition::open(&new_range, price.value, value)?
                        .amounts(price.value)?;
                    let swapped = (target_a - amount_a).abs() * price.value;
                    let cost = config.rebalance_cost + swapped * swap_cost_rate;

                    // A position that cannot pay the cost stays as it is
                    if cost < value {
                        let next = OpenPosition::new(new_range, price, value - cost)?;
                        events.record(SimulationEvent::rebalance(
                            step_number,
                            price,
                            current.range.clone(),
                            next.range.clone(),
                            format_reason(&reason),
                            cost,
                        ));
                        events.record(SimulationEvent::fee_collection(
                            step_number,
                            price,
                            fees - collected_fees,
                            fees,
                        ));
                        collected_fees = fees;
                        realized_il += il;
                        costs += cost;
                        rebalance_count += 1;
                        steps_since_rebalance = 0;
                        was_in_range = next.range.contains(price);
                        range_history.push((step_number, next.range.clone()));
                        open = Some(next);
                    }
                }
                RebalanceAction::Close { .. } => {
                    // Everything goes to token B, so the price no longer matters
                    let cost = (config.rebalance_cost + amount_a * price.value * swap_cost_rate)
                        .min(value);
                    realized_il += il;
                    costs += cost;
                    cash = value - cost;
                    open = None;

                    let total = cash + fees;
                    events.record(SimulationEvent::position_closed(
                        step_number,
                        price,
                        total,
                        fees,
                        il_pct,
                        total - config.initial_capital,
                    ));
                }
            }
        }

        let (value, il) = match &open {
            Some(current) => (
                current.position.value(price.value)?,
                realized_il + current.impermanent_loss(price)?.0,
            ),
            None => (cash, realized_il),
        };
        values.push(value + fees);
        il_history.push(il);
        fee_history.push(fees);
    }

    let final_value = values[values.len() - 1];
    let total_il = il_history[il_history.len() - 1];
    let net_pnl = final_value - config.initial_capital;
    let total_steps = (prices.len() - 1) as u64;

    if let Some(current) = &open {
        events.record(SimulationEvent::position_closed(
            total_steps,
            final_price,
            final_value,
            fees,
            current.impermanent_loss(final_price)?.1,
            net_pnl,
        ));
    }

    let years = config.years(total_steps);
    let per_year = Decimal::from_f64(1.0 / years).unwrap_or(Decimal::ZERO);
    let annual_return = (net_pnl / config.initial_capital)
        .checked_mul(per_year)
        .ok_or("Overflow")?;

    let summary = SimulationSummary {
        initial_capital: config.initial_capital,
        entry_price,
        final_price,
        total_steps,
        steps_in_range,
        final_value,
        total_fees: fees,
        total_il,
        max_il_pct,
        net_pnl,
        rebalance_count,
        total_rebalance_cost: costs,
        max_drawdown_pct: max_drawdown(&values),
        hodl_value,
        vs_hodl: final_value - hodl_value,
        closed_early: open.is_none(),
        annual_return,
        annual_volatility: volatility(&values, config.years(1)),
    };

    Ok(SimulationOutcome {
        summary,
        events: events.events().to_vec(),
        pnl_history: values.iter().map(|v| v - config.initial_capital).collect(),
        il_history,
        fee_history,
        range_history,
    })
}

/// Largest fall from a peak, as a fraction. Never positive.
fn max_drawdown(values: &[Decimal]) -> Decimal {
    let mut peak = Decimal::ZERO;
    let mut worst = Decimal::ZERO;
    for &value in values {
        peak = peak.max(value);
        worst = worst.min((value - peak).checked_div(peak).unwrap_or(Decimal::ZERO));
    }
    worst
}

/// Annual volatility of the returns between values. `None` if they do not vary.
fn volatility(values: &[Decimal], step_years: f64) -> Option<Decimal> {
    let returns: Vec<f64> = values
        .windows(2)
        .filter_map(|w| (w[1].checked_div(w[0])? - Decimal::ONE).to_f64())
        .collect();
    let deviation = standard_deviation(&returns)?;
    Decimal::from_f64(deviation / step_years.sqrt()).filter(|v| *v > Decimal::ZERO)
}

/// Sample standard deviation. `None` with less than two values.
pub(crate) fn standard_deviation(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let variance =
        values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (values.len() - 1) as f64;
    Some(variance.sqrt())
}

/// Formats a rebalance reason as a string.
fn format_reason(reason: &RebalanceReason) -> String {
    let percent = |fraction: &Decimal| (fraction * Decimal::ONE_HUNDRED).round_dp(2);
    match reason {
        RebalanceReason::Periodic { steps_elapsed } => {
            format!("Periodic rebalance after {steps_elapsed} steps")
        }
        RebalanceReason::PriceThreshold { price_change_pct } => {
            format!("Price moved {}%", percent(price_change_pct))
        }
        RebalanceReason::OutOfRange { current_price } => {
            format!("Price {current_price} out of range")
        }
        RebalanceReason::ILThreshold { il_pct } => {
            format!("IL exceeded threshold: {}%", percent(il_pct))
        }
        RebalanceReason::MaxLoss { loss } => format!("Lost {}", loss.round_dp(2)),
        RebalanceReason::Manual => "Manual rebalance".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liquidity::ConstantLiquidity;
    use crate::strategies::{ILLimitStrategy, PeriodicRebalance, StaticRange, ThresholdRebalance};
    use crate::volume::{ConstantVolume, HistoricalVolume};
    use rust_decimal_macros::dec;

    fn range(lower: Decimal, upper: Decimal) -> PriceRange {
        PriceRange::new(Price::new(lower), Price::new(upper))
    }

    fn path(prices: &[Decimal]) -> Vec<Price> {
        prices.iter().copied().map(Price::new).collect()
    }

    /// 400 of capital in a range whose square roots are 8 and 12.5. At price 100
    /// the liquidity is 100, with 2 of token A and 200 of token B.
    fn config() -> SimulationConfig {
        SimulationConfig::new(dec!(400), range(dec!(64), dec!(156.25)))
            .with_slippage(dec!(0))
            .with_rebalance_cost(dec!(0))
    }

    fn run(
        config: &SimulationConfig,
        prices: &[Decimal],
        volume: Decimal,
        strategy: &dyn RebalanceStrategy,
    ) -> SimulationSummary {
        simulate(
            config,
            &path(prices),
            &ConstantVolume(volume),
            &ConstantLiquidity(dec!(900)),
            strategy,
        )
        .unwrap()
        .summary
    }

    #[test]
    fn a_fall_without_fees_never_beats_hodl() {
        let summary = run(&config(), &[dec!(100), dec!(50)], dec!(0), &StaticRange);

        // LP: 4.5 A at 50 = 225. HODL: 2 A at 50 + 200 = 300
        assert_eq!(summary.final_value.round_dp(20), dec!(225));
        assert_eq!(summary.hodl_value.round_dp(20), dec!(300));
        assert_eq!(summary.vs_hodl.round_dp(20), dec!(-75));
        assert_eq!(summary.total_il.round_dp(20), dec!(-75));
        assert_eq!(summary.max_il_pct.round_dp(20), dec!(-0.25));
        assert_eq!(summary.max_drawdown_pct.round_dp(20), dec!(-0.4375));
        assert_eq!(summary.net_pnl.round_dp(20), dec!(-175));
    }

    #[test]
    fn a_rise_sells_token_a_on_the_way() {
        let summary = run(&config(), &[dec!(100), dec!(121)], dec!(0), &StaticRange);

        // b = 100 * (11 - 8) = 300, a = 100 * (1/11 - 1/12.5) at 121 = 132
        assert_eq!(summary.final_value.round_dp(15), dec!(432));
        assert_eq!(summary.hodl_value.round_dp(15), dec!(442));
        assert_eq!(summary.vs_hodl.round_dp(15), dec!(-10));
    }

    #[test]
    fn without_fees_no_price_beats_hodl() {
        for price in 1..400 {
            let summary = run(
                &config(),
                &[dec!(100), Decimal::from(price)],
                dec!(0),
                &StaticRange,
            );
            assert!(summary.total_il <= Decimal::ZERO);
            assert!(summary.vs_hodl < dec!(0.0000000001), "price {price}");
        }
    }

    #[test]
    fn fees_follow_the_own_share_of_the_liquidity() {
        let config = config().with_protocol_fee(dec!(0.1));
        let summary = run(
            &config,
            &[dec!(100), dec!(100), dec!(200)],
            dec!(10_000),
            &StaticRange,
        );

        // One step in range: 10000 * 0.3% * 90% * 100 / (100 + 900)
        assert_eq!(summary.steps_in_range, 1);
        assert_eq!(summary.time_in_range_pct(), dec!(0.5));
        assert_eq!(summary.total_fees.round_dp(15), dec!(2.7));
    }

    #[test]
    fn historical_volume_is_used_step_by_step() {
        let outcome = simulate(
            &config(),
            &path(&[dec!(100), dec!(100), dec!(100)]),
            // The volume of the first candle is from before the entry
            &HistoricalVolume(vec![dec!(999_999), dec!(10_000), dec!(20_000)]),
            &ConstantLiquidity(dec!(900)),
            &StaticRange,
        )
        .unwrap();

        let fees: Vec<_> = outcome.fee_history.iter().map(|f| f.round_dp(15)).collect();
        assert_eq!(fees, [dec!(0), dec!(3), dec!(9)]);
    }

    #[test]
    fn rebalancing_realizes_the_loss_and_costs_money() {
        let config = config()
            .with_slippage(dec!(0.007))
            .with_rebalance_cost(dec!(1));
        // Leaves the range at 50, rebalances to 40-60 and comes back to the entry
        let strategy = ThresholdRebalance::new(dec!(10), dec!(0.4));
        let summary = run(&config, &[dec!(100), dec!(50)], dec!(0), &strategy);

        assert_eq!(summary.rebalance_count, 1);
        assert_eq!(summary.total_il.round_dp(20), dec!(-75));
        // The position was worth 225, all in token A. The new range needs
        // sqrt(50) * (1 - sqrt(50/60)) of A and sqrt(50) - sqrt(40) of B per unit of
        // liquidity in value: 54.79...% of token B, swapped at 0.3% + 0.7%
        let b_share = 0.746_512_7 / (0.746_512_7 + 0.616_080_8);
        let expected = 1.0 + 225.0 * b_share * 0.01;
        let cost = summary.total_rebalance_cost.to_f64().unwrap();
        assert!((cost - expected).abs() < 1e-3, "{cost} vs {expected}");
        assert_eq!(
            summary.final_value.round_dp(15),
            (dec!(225) - summary.total_rebalance_cost).round_dp(15)
        );
    }

    #[test]
    fn a_rebalance_restarts_the_entry() {
        let strategy = PeriodicRebalance::new(1, dec!(0.4)).only_when_out_of_range(true);
        let outcome = simulate(
            &config(),
            &path(&[dec!(100), dec!(50), dec!(50)]),
            &ConstantVolume(dec!(0)),
            &ConstantLiquidity(dec!(900)),
            &strategy,
        )
        .unwrap();

        // The loss is realized once and does not grow if the price stays
        assert_eq!(outcome.summary.rebalance_count, 1);
        assert_eq!(outcome.il_history[1].round_dp(15), dec!(-75));
        assert_eq!(outcome.il_history[2].round_dp(15), dec!(-75));
        assert_eq!(outcome.range_history[1].1, range(dec!(40), dec!(60)));
    }

    #[test]
    fn an_early_close_freezes_the_value() {
        let strategy = ILLimitStrategy::new(dec!(0.05), dec!(0.4)).with_close_on_limit(true);
        let prices = [dec!(100), dec!(50), dec!(10), dec!(500)];
        let outcome = simulate(
            &config().with_slippage(dec!(0.007)),
            &path(&prices),
            &ConstantVolume(dec!(10_000)),
            &ConstantLiquidity(dec!(900)),
            &strategy,
        )
        .unwrap();
        let summary = outcome.summary;

        // 225 in token A sold at a cost of 1%, and no more fees
        assert!(summary.closed_early);
        assert_eq!(summary.final_value.round_dp(15), dec!(222.75));
        assert_eq!(summary.total_fees, dec!(0));
        assert_eq!(outcome.pnl_history.len(), prices.len());
        assert_eq!(outcome.pnl_history[1], outcome.pnl_history[3]);
    }

    #[test]
    fn final_value_adds_up() {
        let config = config()
            .with_slippage(dec!(0.001))
            .with_rebalance_cost(dec!(0.5));
        let prices = [100, 90, 60, 75, 110, 170, 160].map(Decimal::from);
        let strategy = ThresholdRebalance::new(dec!(0.08), dec!(0.3));
        let outcome = simulate(
            &config,
            &path(&prices),
            &ConstantVolume(dec!(5_000)),
            &ConstantLiquidity(dec!(900)),
            &strategy,
        )
        .unwrap();

        assert!(outcome.summary.rebalance_count > 1);
        let last = outcome.pnl_history.last().unwrap();
        assert_eq!(*last, outcome.summary.net_pnl);
        assert!(outcome.il_history.windows(2).all(|w| w[0] <= Decimal::ZERO));
        assert!(outcome.summary.max_drawdown_pct <= Decimal::ZERO);
        assert!(outcome.summary.annual_volatility.unwrap() > Decimal::ZERO);
    }

    #[test]
    fn invalid_input_is_an_error() {
        let run = |config: &SimulationConfig, prices: &[Decimal]| {
            simulate(
                config,
                &path(prices),
                &ConstantVolume(dec!(0)),
                &ConstantLiquidity(dec!(0)),
                &StaticRange,
            )
            .map(|o| o.summary.final_value)
        };

        assert_eq!(
            run(&config(), &[dec!(100)]),
            Err(SimulationError::NotEnoughPrices)
        );
        assert!(run(&config(), &[dec!(100), dec!(0)]).is_err());
        let inverted = SimulationConfig::new(dec!(400), range(dec!(2), dec!(1)));
        assert!(run(&inverted, &[dec!(100), dec!(100)]).is_err());
    }
}
