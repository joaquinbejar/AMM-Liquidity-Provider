//! Decision engine for strategy execution.

use super::Decision;
use crate::monitor::MonitoredPosition;
use clmm_lp_protocols::prelude::WhirlpoolState;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use tracing::debug;

/// When to move a position to a new range. The rules are the ones of the
/// simulations, so a backtest describes what the executor does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebalanceRule {
    /// Never.
    Never,
    /// Every `min_rebalance_interval_hours`.
    Periodic,
    /// Out of range, or this far from the center of the range, as a fraction.
    Threshold(Decimal),
    /// Out of range, or with this impermanent loss, as a positive fraction.
    ILLimit(Decimal),
}

/// Configuration for the decision engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionConfig {
    /// When to rebalance.
    pub rule: RebalanceRule,
    /// Impermanent loss that closes the position, as a positive fraction.
    pub max_il: Option<Decimal>,
    /// Minimum time between rebalances in hours.
    pub min_rebalance_interval_hours: u64,
    /// Total width of the new ranges, as a fraction of the price (0.10 is ±5%).
    pub range_width_pct: Decimal,
    /// Whether to auto-collect fees.
    pub auto_collect_fees: bool,
    /// Minimum fees to collect in USD.
    pub min_fees_to_collect: Decimal,
}

impl Default for DecisionConfig {
    fn default() -> Self {
        Self {
            rule: RebalanceRule::ILLimit(Decimal::new(5, 2)), // 5%
            max_il: Some(Decimal::new(15, 2)),                // 15%
            min_rebalance_interval_hours: 24,
            range_width_pct: Decimal::new(10, 2), // 10%
            auto_collect_fees: true,
            min_fees_to_collect: Decimal::new(10, 0), // $10
        }
    }
}

/// Context for making decisions.
#[derive(Debug, Clone)]
pub struct DecisionContext {
    /// Current position state.
    pub position: MonitoredPosition,
    /// Current pool state.
    pub pool: WhirlpoolState,
    /// Hours since last rebalance.
    pub hours_since_rebalance: u64,
}

/// Decision engine for automated strategy execution.
pub struct DecisionEngine {
    /// Configuration.
    config: DecisionConfig,
}

impl DecisionEngine {
    /// Creates a new decision engine.
    #[must_use]
    pub fn new(config: DecisionConfig) -> Self {
        Self { config }
    }

    /// Makes a decision for a position.
    pub fn decide(&self, context: &DecisionContext) -> Decision {
        let position = &context.position;
        let pool = &context.pool;

        debug!(
            position = %position.address,
            in_range = position.in_range,
            il_pct = %position.pnl.il_pct,
            "Evaluating position"
        );

        // Only losses count: rounding can leave a tiny gain
        let loss = -position.pnl.il_pct;
        if self.config.max_il.is_some_and(|max| loss > max) {
            debug!("IL exceeds the maximum, recommending close");
            return Decision::Close;
        }

        // Check for fee collection
        if self.config.auto_collect_fees
            && position.pnl.pending_fees_usd > self.config.min_fees_to_collect
        {
            debug!("Fees exceed threshold, recommending collection");
            return Decision::CollectFees;
        }

        let must_rebalance = match self.config.rule {
            RebalanceRule::Never => false,
            RebalanceRule::Periodic => true,
            RebalanceRule::Threshold(max) => {
                !position.in_range
                    || distance_to_center(
                        pool.tick_current,
                        position.on_chain.tick_lower,
                        position.on_chain.tick_upper,
                    ) >= max.to_f64().unwrap_or(f64::INFINITY)
            }
            RebalanceRule::ILLimit(max) => !position.in_range || loss >= max,
        };
        if must_rebalance
            && context.hours_since_rebalance >= self.config.min_rebalance_interval_hours
        {
            let (new_tick_lower, new_tick_upper) = self.calculate_new_range(pool);
            debug!(new_tick_lower, new_tick_upper, "Recommending rebalance");
            return Decision::Rebalance {
                new_tick_lower,
                new_tick_upper,
            };
        }

        // Default: hold
        Decision::Hold
    }

    /// Calculates a new range centered on current price.
    fn calculate_new_range(&self, pool: &WhirlpoolState) -> (i32, i32) {
        clmm_lp_protocols::prelude::calculate_tick_range(
            pool.tick_current,
            self.config.range_width_pct,
            pool.tick_spacing,
        )
    }

    /// Updates the configuration.
    pub fn set_config(&mut self, config: DecisionConfig) {
        self.config = config;
    }

    /// Gets the current configuration.
    #[must_use]
    pub fn config(&self) -> &DecisionConfig {
        &self.config
    }
}

/// Distance from the current price to the middle of a range, as a fraction of it.
fn distance_to_center(tick: i32, tick_lower: i32, tick_upper: i32) -> f64 {
    // Prices relative to the lower one, so the token decimals do not matter
    let price = |tick: i32| 1.0001_f64.powi(tick.saturating_sub(tick_lower));
    let center = (1.0 + price(tick_upper)) / 2.0;
    (price(tick) / center - 1.0).abs()
}

impl Default for DecisionEngine {
    fn default() -> Self {
        Self::new(DecisionConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::PositionPnL;
    use solana_sdk::pubkey::Pubkey;

    fn create_test_context(in_range: bool, il_pct: Decimal) -> DecisionContext {
        let position = MonitoredPosition {
            address: Pubkey::new_unique(),
            pool: Pubkey::new_unique(),
            on_chain: clmm_lp_protocols::prelude::OnChainPosition {
                address: Pubkey::new_unique(),
                pool: Pubkey::new_unique(),
                mint: Pubkey::new_unique(),
                owner: None,
                tick_lower: -1000,
                tick_upper: 1000,
                liquidity: 1000000,
                fee_growth_inside_a: 0,
                fee_growth_inside_b: 0,
                fees_owed_a: 0,
                fees_owed_b: 0,
            },
            pnl: PositionPnL {
                il_pct,
                ..Default::default()
            },
            in_range,
            last_updated: chrono::Utc::now(),
        };

        let pool = WhirlpoolState {
            address: String::new(),
            token_mint_a: Pubkey::new_unique(),
            token_mint_b: Pubkey::new_unique(),
            tick_current: 0,
            tick_spacing: 64,
            sqrt_price: 1 << 64,
            price: Decimal::ONE,
            liquidity: 1000000,
            fee_rate_millionths: 3_000,
            protocol_fee_rate_bps: 0,
            fee_growth_global_a: 0,
            fee_growth_global_b: 0,
        };

        DecisionContext {
            position,
            pool,
            hours_since_rebalance: 48,
        }
    }

    #[test]
    fn test_hold_decision() {
        let engine = DecisionEngine::default();
        let context = create_test_context(true, Decimal::ZERO);

        let decision = engine.decide(&context);
        assert!(matches!(decision, Decision::Hold));
    }

    #[test]
    fn test_rebalance_on_range_exit() {
        let engine = DecisionEngine::default();
        let context = create_test_context(false, Decimal::ZERO);

        let decision = engine.decide(&context);
        assert!(matches!(decision, Decision::Rebalance { .. }));
    }

    #[test]
    fn test_close_on_high_il() {
        let engine = DecisionEngine::default();
        let context = create_test_context(true, Decimal::new(-20, 2)); // 20% IL

        let decision = engine.decide(&context);
        assert!(matches!(decision, Decision::Close));
    }

    fn rebalances(rule: RebalanceRule, context: &DecisionContext) -> bool {
        let engine = DecisionEngine::new(DecisionConfig {
            rule,
            max_il: None,
            ..DecisionConfig::default()
        });
        matches!(engine.decide(context), Decision::Rebalance { .. })
    }

    #[test]
    fn each_rule_has_its_own_trigger() {
        let (threshold, limit) = (Decimal::new(5, 2), Decimal::new(3, 2));
        let quiet = create_test_context(true, Decimal::ZERO);
        let out = create_test_context(false, Decimal::ZERO);
        let losing = create_test_context(true, Decimal::new(-4, 2));
        // The range is of 1000 ticks to each side: 900 ticks are a 9%
        let mut moved = create_test_context(true, Decimal::ZERO);
        moved.pool.tick_current = 900;

        for (rule, expected) in [
            (RebalanceRule::Never, [false, false, false, false]),
            (RebalanceRule::Periodic, [true, true, true, true]),
            (
                RebalanceRule::Threshold(threshold),
                [false, true, false, true],
            ),
            (RebalanceRule::ILLimit(limit), [false, true, true, false]),
        ] {
            let actual = [&quiet, &out, &losing, &moved].map(|c| rebalances(rule, c));
            assert_eq!(actual, expected, "{rule:?}");
        }
    }

    #[test]
    fn rebalances_wait_for_the_minimum_interval() {
        let mut context = create_test_context(false, Decimal::ZERO);
        context.hours_since_rebalance = 1;

        assert!(!rebalances(RebalanceRule::Periodic, &context));
    }
}
