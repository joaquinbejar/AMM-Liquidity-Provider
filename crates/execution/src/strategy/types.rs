//! Strategy decision types.

/// Decision made by the strategy engine.
#[derive(Debug, Clone)]
pub enum Decision {
    /// Hold current position.
    Hold,
    /// Rebalance to a new range.
    Rebalance {
        /// New lower tick.
        new_tick_lower: i32,
        /// New upper tick.
        new_tick_upper: i32,
    },
    /// Close the position.
    Close,
    /// Collect fees.
    CollectFees,
}

impl Decision {
    /// Returns a human-readable description.
    #[must_use]
    pub fn description(&self) -> String {
        match self {
            Self::Hold => "Hold current position".to_string(),
            Self::Rebalance {
                new_tick_lower,
                new_tick_upper,
            } => {
                format!(
                    "Rebalance to ticks [{}, {}]",
                    new_tick_lower, new_tick_upper
                )
            }
            Self::Close => "Close position".to_string(),
            Self::CollectFees => "Collect accumulated fees".to_string(),
        }
    }

    /// Name of the action.
    #[must_use]
    pub fn action(&self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Rebalance { .. } => "rebalance",
            Self::Close => "close",
            Self::CollectFees => "collect",
        }
    }

    /// Returns true if this decision requires a transaction.
    #[must_use]
    pub fn requires_transaction(&self) -> bool {
        !matches!(self, Self::Hold)
    }
}
