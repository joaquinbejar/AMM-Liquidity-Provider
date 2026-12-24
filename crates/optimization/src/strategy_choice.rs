use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use std::fmt;

/// A rebalancing strategy with its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyChoice {
    /// Never rebalances.
    Static,
    /// Rebalances every number of steps.
    Periodic {
        /// Steps between rebalances.
        interval: u64,
    },
    /// Rebalances out of range, or far from the center of the range.
    Threshold {
        /// Distance to the center, as a fraction.
        threshold: Decimal,
    },
    /// Rebalances out of range, or with too much impermanent loss.
    ILLimit {
        /// Impermanent loss, as a positive fraction.
        max_il: Decimal,
    },
}

impl StrategyChoice {
    /// Creates the strategy. New ranges have the given width (0.10 is ±5%).
    #[must_use]
    pub fn build(self, range_width: Decimal) -> Box<dyn RebalanceStrategy> {
        match self {
            Self::Static => Box::new(StaticRange),
            Self::Periodic { interval } => Box::new(PeriodicRebalance::new(interval, range_width)),
            Self::Threshold { threshold } => {
                Box::new(ThresholdRebalance::new(threshold, range_width))
            }
            Self::ILLimit { max_il } => Box::new(ILLimitStrategy::new(max_il, range_width)),
        }
    }
}

impl fmt::Display for StrategyChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let percent = |fraction: &Decimal| (fraction * Decimal::ONE_HUNDRED).normalize();
        match self {
            Self::Static => write!(f, "Static"),
            Self::Periodic { interval } => write!(f, "Periodic (every {interval} steps)"),
            Self::Threshold { threshold } => write!(f, "Threshold ({}%)", percent(threshold)),
            Self::ILLimit { max_il } => write!(f, "IL limit ({}%)", percent(max_il)),
        }
    }
}
