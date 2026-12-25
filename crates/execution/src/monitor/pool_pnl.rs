//! PnL of a pool: what is open, what is over, and what the operations cost.

use super::PoolPositions;
use crate::operations::PoolTotals;
use chrono::{DateTime, TimeDelta, Utc};
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;

/// Values older than this are not used to decide.
const MAX_AGE: TimeDelta = TimeDelta::minutes(10);

/// PnL of the positions of a pool since tracking began. Closing a position, or
/// changing it, moves its PnL from `open_usd` to `realized_usd`: the sum does not jump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PoolPnL {
    /// Open positions.
    pub positions: u32,
    /// Open positions without prices, not included in the totals.
    pub unvalued: u32,
    /// Value in USD of the open positions, without fees.
    pub value_usd: Decimal,
    /// Value in USD of the open positions when their PnL started.
    pub entry_value_usd: Decimal,
    /// PnL of the open positions.
    pub open_usd: Decimal,
    /// PnL of the positions that are over.
    pub realized_usd: Decimal,
    /// Fees earned, included in the PnL.
    pub fees_usd: Decimal,
    /// Rewards earned, included in the PnL.
    pub rewards_usd: Decimal,
    /// Transactions and swaps, not included in the PnL of any position.
    pub cost_usd: Decimal,
    /// Mean impermanent loss of the open positions, as a fraction.
    pub il_pct: Decimal,
    /// Whether every value is recent. Decisions need it.
    pub fresh: bool,
}

impl PoolPnL {
    /// Adds the positions of a wallet, or all of them.
    #[must_use]
    pub fn new(
        positions: &PoolPositions,
        costs: &PoolTotals,
        owner: Option<Pubkey>,
        now: DateTime<Utc>,
    ) -> Self {
        let is_recent = |time: Option<DateTime<Utc>>| time.is_some_and(|t| now - t <= MAX_AGE);
        let mut pnl = Self {
            cost_usd: costs.cost_usd,
            fresh: is_recent(positions.updated_at),
            ..Self::default()
        };
        let ours = |wallet: Option<Pubkey>| owner.is_none() || wallet == owner;

        for position in positions.open.iter().filter(|p| ours(p.on_chain.owner)) {
            pnl.positions += 1;
            pnl.fresh &= is_recent(position.pnl.valued_at);
            if position.pnl.valued_at.is_none() {
                pnl.unvalued += 1;
                continue;
            }
            pnl.value_usd += position.pnl.current_value_usd;
            pnl.entry_value_usd += position.pnl.entry_value_usd;
            pnl.open_usd += position.pnl.net_pnl_usd;
            pnl.fees_usd += position.pnl.fees_usd;
            pnl.rewards_usd += position.pnl.rewards_usd;
            pnl.il_pct += position.pnl.il_pct;
        }
        pnl.il_pct = pnl
            .il_pct
            .checked_div(Decimal::from(pnl.positions - pnl.unvalued))
            .unwrap_or_default();

        for result in positions.realized.iter().filter(|r| ours(r.owner)) {
            pnl.realized_usd += result.net_usd();
            pnl.fees_usd += result.fees_usd;
            pnl.rewards_usd += result.rewards_usd;
        }
        pnl
    }

    /// Total PnL, after costs.
    #[must_use]
    pub fn net_usd(&self) -> Decimal {
        self.open_usd + self.realized_usd - self.cost_usd
    }
}
