//! PnL tracking for LP positions.
//!
//! PnL is measured from a baseline: the first time a position is seen, or the
//! last time its liquidity changed. The chain does not store the entry price. What a
//! position made until then is kept as a [`RealizedPnL`].

use crate::operations::{as_string, optional_key};
use clmm_lp_protocols::prelude::{PositionReward, PositionSnapshot};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use tracing::info;

/// USD value and PnL of a position.
#[derive(Debug, Clone, Default)]
pub struct PositionPnL {
    /// When the position was last valued. `None` until there are prices for it.
    pub valued_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Start of the PnL.
    pub tracked_since: Option<chrono::DateTime<chrono::Utc>>,
    /// Entry value in USD.
    pub entry_value_usd: Decimal,
    /// Current value in USD, without fees.
    pub current_value_usd: Decimal,
    /// Value in USD of holding the entry tokens instead.
    pub hodl_value_usd: Decimal,
    /// Uncollected fees in token A.
    pub pending_fees_a: u64,
    /// Uncollected fees in token B.
    pub pending_fees_b: u64,
    /// Uncollected fees in USD.
    pub pending_fees_usd: Decimal,
    /// Fees earned in token A since `tracked_since`, collected or not.
    pub fees_earned_a: u64,
    /// Fees earned in token B since `tracked_since`, collected or not.
    pub fees_earned_b: u64,
    /// Fees earned in USD, at current prices.
    pub fees_usd: Decimal,
    /// Uncollected rewards in USD. Tokens that never had a price count as zero.
    pub pending_rewards_usd: Decimal,
    /// Rewards earned in USD since `tracked_since`, at current prices.
    pub rewards_usd: Decimal,
    /// Impermanent loss as a fraction of the HODL value (-0.05 is a 5% loss).
    pub il_pct: Decimal,
    /// Net PnL in USD: value change plus earned fees and rewards.
    pub net_pnl_usd: Decimal,
    /// Net PnL percentage (5 is 5%).
    pub net_pnl_pct: Decimal,
    /// Annualized return percentage.
    pub apy: Decimal,
}

/// What a position made between two moments, once it is over: it was closed, or its
/// liquidity changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealizedPnL {
    /// Position. With `since`, it identifies the result.
    #[serde(with = "as_string")]
    pub position: Pubkey,
    /// Pool.
    #[serde(with = "as_string")]
    pub pool: Pubkey,
    /// Wallet, if known.
    #[serde(with = "optional_key")]
    pub owner: Option<Pubkey>,
    /// Start.
    pub since: chrono::DateTime<chrono::Utc>,
    /// Last time it was valued.
    pub until: chrono::DateTime<chrono::Utc>,
    /// Value in USD at the start.
    pub entry_value_usd: Decimal,
    /// Value in USD at the end, without fees.
    pub exit_value_usd: Decimal,
    /// Value in USD, at the end, of holding the tokens instead.
    pub hodl_value_usd: Decimal,
    /// Fees in USD.
    pub fees_usd: Decimal,
    /// Rewards in USD.
    pub rewards_usd: Decimal,
}

impl RealizedPnL {
    /// Net PnL in USD.
    #[must_use]
    pub fn net_usd(&self) -> Decimal {
        self.exit_value_usd - self.entry_value_usd + self.fees_usd + self.rewards_usd
    }
}

/// Fees of one token since the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct FeeCounter {
    baseline: u64,
    last_pending: u64,
    collected: u64,
}

impl FeeCounter {
    fn new(pending: u64) -> Self {
        Self {
            baseline: pending,
            last_pending: pending,
            collected: 0,
        }
    }

    /// Updates the pending fees and returns the earned ones.
    fn update(&mut self, pending: u64) -> u64 {
        // Pending fees only go down when they are collected
        if pending < self.last_pending {
            self.collected = self.collected.saturating_add(self.last_pending);
        }
        self.last_pending = pending;
        self.collected
            .saturating_add(pending)
            .saturating_sub(self.baseline)
    }
}

/// Where the PnL of a position starts. The chain does not store it, so it has
/// to be saved to survive a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PnLBaseline {
    since: chrono::DateTime<chrono::Utc>,
    #[serde(with = "u128_string")]
    liquidity: u128,
    amount_a: u64,
    amount_b: u64,
    value_usd: Decimal,
    fees_a: FeeCounter,
    fees_b: FeeCounter,
    /// The ones saved before 0.4.0 have no pool, owner, rewards nor last value.
    #[serde(default, with = "optional_key")]
    pool: Option<Pubkey>,
    #[serde(default, with = "optional_key")]
    owner: Option<Pubkey>,
    #[serde(default)]
    rewards: Vec<RewardCounter>,
    #[serde(default)]
    last: Option<Valuation>,
    /// Slot of the last snapshot.
    #[serde(default)]
    slot: u64,
}

/// Reward of a pool since the baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RewardCounter {
    #[serde(with = "as_string")]
    mint: Pubkey,
    /// Last known price in USD: a failure of the prices is not a loss.
    price: Decimal,
    amount: FeeCounter,
}

/// Last value of a position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Valuation {
    at: chrono::DateTime<chrono::Utc>,
    value_usd: Decimal,
    hodl_usd: Decimal,
    fees_usd: Decimal,
    rewards_usd: Decimal,
}

impl PnLBaseline {
    /// Result of the position until it was last valued.
    fn realized(&self, position: Pubkey) -> Option<RealizedPnL> {
        let last = self.last.as_ref()?;
        Some(RealizedPnL {
            position,
            pool: self.pool?,
            owner: self.owner,
            since: self.since,
            until: last.at,
            entry_value_usd: self.value_usd,
            exit_value_usd: last.value_usd,
            hodl_value_usd: last.hodl_usd,
            fees_usd: last.fees_usd,
            rewards_usd: last.rewards_usd,
        })
    }

    /// Updates the rewards. Returns the USD value of the uncollected and of the
    /// earned ones.
    fn update_rewards(
        &mut self,
        rewards: &[PositionReward],
        prices: &HashMap<Pubkey, Decimal>,
    ) -> Option<(Decimal, Decimal)> {
        let (mut pending, mut earned) = (Decimal::ZERO, Decimal::ZERO);
        for reward in rewards {
            let index = match self.rewards.iter().position(|r| r.mint == reward.mint) {
                Some(index) => index,
                None => {
                    self.rewards.push(RewardCounter {
                        mint: reward.mint,
                        price: Decimal::ZERO,
                        amount: FeeCounter::new(reward.amount),
                    });
                    self.rewards.len() - 1
                }
            };
            let counter = &mut self.rewards[index];
            if let Some(price) = prices.get(&reward.mint) {
                counter.price = *price;
            }
            let total = counter.amount.update(reward.amount);
            let usd = |amount| token_value(amount, reward.decimals, counter.price);
            pending = pending.checked_add(usd(reward.amount)?)?;
            earned = earned.checked_add(usd(total)?)?;
        }
        Some((pending, earned))
    }
}

/// Tracks PnL for multiple positions.
#[derive(Debug, Default)]
pub struct PnLTracker {
    /// Baselines by position.
    entries: HashMap<Pubkey, PnLBaseline>,
    /// Results that nobody took yet.
    realized: Vec<RealizedPnL>,
}

impl PnLTracker {
    /// Creates a new PnL tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Values a position with some prices in USD, setting its baseline if needed.
    ///
    /// Returns `None` if the price of a token of the pool is missing, or if a value
    /// does not fit in a `Decimal`.
    pub fn update(
        &mut self,
        snapshot: &PositionSnapshot,
        prices: &HashMap<Pubkey, Decimal>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<PositionPnL> {
        let price_a_usd = *prices.get(&snapshot.pool.token_mint_a)?;
        let price_b_usd = *prices.get(&snapshot.pool.token_mint_b)?;
        let usd = |amount_a: u64, amount_b: u64| {
            token_value(amount_a, snapshot.decimals_a, price_a_usd)?.checked_add(token_value(
                amount_b,
                snapshot.decimals_b,
                price_b_usd,
            )?)
        };
        let value = usd(snapshot.amount_a, snapshot.amount_b)?;
        let address = snapshot.position.address;

        let changed = self
            .entries
            .get(&address)
            .is_some_and(|e| e.liquidity != snapshot.position.liquidity);
        if changed {
            info!(position = %address, "Liquidity changed, PnL starts again");
            self.finish(&address);
        }
        let entry = self.entries.entry(address).or_insert_with(|| PnLBaseline {
            since: now,
            liquidity: snapshot.position.liquidity,
            amount_a: snapshot.amount_a,
            amount_b: snapshot.amount_b,
            value_usd: value,
            fees_a: FeeCounter::new(snapshot.fees_a),
            fees_b: FeeCounter::new(snapshot.fees_b),
            pool: None,
            owner: None,
            rewards: Vec::new(),
            last: None,
            slot: snapshot.slot,
        });
        entry.slot = snapshot.slot;
        entry.pool = Some(snapshot.position.pool);
        entry.owner = snapshot.position.owner;

        let hodl = usd(entry.amount_a, entry.amount_b)?;
        let fees_earned_a = entry.fees_a.update(snapshot.fees_a);
        let fees_earned_b = entry.fees_b.update(snapshot.fees_b);
        let fees_usd = usd(fees_earned_a, fees_earned_b)?;
        let (pending_rewards_usd, rewards_usd) = entry.update_rewards(&snapshot.rewards, prices)?;
        let net_pnl_usd = value
            .checked_sub(entry.value_usd)?
            .checked_add(fees_usd)?
            .checked_add(rewards_usd)?;
        entry.last = Some(Valuation {
            at: now,
            value_usd: value,
            hodl_usd: hodl,
            fees_usd,
            rewards_usd,
        });

        let net_pnl_pct = ratio(net_pnl_usd, entry.value_usd)?.checked_mul(Decimal::ONE_HUNDRED)?;
        // Less than a day is not annualized any further, it would only be noise
        let days = (now - entry.since).as_seconds_f64() / 86_400.0;
        let apy = net_pnl_pct
            .checked_div(Decimal::from_f64(days.max(1.0))?)?
            .checked_mul(Decimal::from(365))?;

        Some(PositionPnL {
            valued_at: Some(now),
            tracked_since: Some(entry.since),
            entry_value_usd: entry.value_usd,
            current_value_usd: value,
            hodl_value_usd: hodl,
            pending_fees_a: snapshot.fees_a,
            pending_fees_b: snapshot.fees_b,
            pending_fees_usd: usd(snapshot.fees_a, snapshot.fees_b)?,
            fees_earned_a,
            fees_earned_b,
            fees_usd,
            pending_rewards_usd,
            rewards_usd,
            il_pct: ratio(value.checked_sub(hodl)?, hodl)?,
            net_pnl_usd,
            net_pnl_pct,
            apy,
        })
    }

    /// Replaces the baselines of these positions.
    pub fn restore(&mut self, baselines: HashMap<Pubkey, PnLBaseline>) {
        self.entries.extend(baselines);
    }

    /// Whether a snapshot is older than the last one, because another RPC node
    /// answered. Its fees would look like collected.
    #[must_use]
    pub fn is_old(&self, snapshot: &PositionSnapshot) -> bool {
        let entry = self.entries.get(&snapshot.position.address);
        entry.is_some_and(|e| snapshot.slot < e.slot)
    }

    /// Returns the baseline of a position.
    #[must_use]
    pub fn baseline(&self, position: &Pubkey) -> Option<&PnLBaseline> {
        self.entries.get(position)
    }

    /// Forgets a position that is over, keeping its result.
    pub fn finish(&mut self, position: &Pubkey) {
        let baseline = self.entries.remove(position);
        if let Some(result) = baseline.and_then(|b| b.realized(*position))
            && !self
                .realized
                .iter()
                .any(|r| (r.position, r.since) == (result.position, result.since))
        {
            self.realized.push(result);
        }
    }

    /// Results of the positions that are over.
    #[must_use]
    pub fn realized(&self) -> &[RealizedPnL] {
        &self.realized
    }

    /// Takes the results of the positions that are over.
    pub fn take_realized(&mut self) -> Vec<RealizedPnL> {
        std::mem::take(&mut self.realized)
    }

    /// Gives back results that could not be saved.
    pub fn put_back(&mut self, results: Vec<RealizedPnL>) {
        self.realized.extend(results);
    }

    /// Positions that a wallet had the last time they were valued.
    pub fn owned_by(&self, wallet: &Pubkey) -> impl Iterator<Item = Pubkey> {
        let owned = self
            .entries
            .iter()
            .filter(move |(_, b)| b.owner == Some(*wallet));
        owned.map(|(address, _)| *address)
    }
}

/// JSON numbers cannot hold every `u128`.
mod u128_string {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &u128, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u128, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

/// Value of a raw token amount.
fn token_value(amount: u64, decimals: u8, price: Decimal) -> Option<Decimal> {
    Decimal::try_from_i128_with_scale(i128::from(amount), u32::from(decimals))
        .ok()?
        .checked_mul(price)
}

/// Divides, giving zero when there is nothing to compare with.
fn ratio(value: Decimal, total: Decimal) -> Option<Decimal> {
    if total.is_zero() {
        return Some(Decimal::ZERO);
    }
    value.checked_div(total)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use clmm_lp_protocols::prelude::{OnChainPosition, WhirlpoolState};
    use rust_decimal_macros::dec;

    /// A SOL/USDC position worth `amount_a` SOL and `amount_b` USDC.
    pub(crate) fn snapshot(amount_a: u64, amount_b: u64) -> PositionSnapshot {
        let pool = Pubkey::new_unique();
        PositionSnapshot {
            position: OnChainPosition {
                address: Pubkey::new_unique(),
                pool,
                mint: Pubkey::new_unique(),
                owner: None,
                tick_lower: -64,
                tick_upper: 64,
                liquidity: 1_000,
                fee_growth_inside_a: 0,
                fee_growth_inside_b: 0,
                fees_owed_a: 0,
                fees_owed_b: 0,
            },
            pool: WhirlpoolState {
                address: pool.to_string(),
                token_mint_a: Pubkey::new_unique(),
                token_mint_b: Pubkey::new_unique(),
                tick_current: 0,
                tick_spacing: 64,
                sqrt_price: 1 << 64,
                price: Decimal::ONE,
                liquidity: 1_000,
                fee_rate_millionths: 3_000,
                protocol_fee_rate_bps: 0,
                fee_growth_global_a: 0,
                fee_growth_global_b: 0,
                rewards: vec![],
            },
            amount_a,
            amount_b,
            fees_a: 0,
            fees_b: 0,
            decimals_a: 9,
            decimals_b: 6,
            rewards: vec![],
            slot: 10,
        }
    }

    /// Prices in USD of the tokens of a position.
    pub(crate) fn prices(
        snapshot: &PositionSnapshot,
        a: Decimal,
        b: Decimal,
    ) -> HashMap<Pubkey, Decimal> {
        HashMap::from([
            (snapshot.pool.token_mint_a, a),
            (snapshot.pool.token_mint_b, b),
        ])
    }

    const SOL: u64 = 1_000_000_000;
    const USDC: u64 = 1_000_000;

    #[test]
    fn pnl_starts_at_zero() {
        let mut tracker = PnLTracker::new();
        let mut snapshot = snapshot(2 * SOL, 100 * USDC);
        snapshot.fees_b = 7 * USDC;

        let pnl = tracker
            .update(
                &snapshot,
                &prices(&snapshot, dec!(50), dec!(1)),
                chrono::Utc::now(),
            )
            .unwrap();

        assert_eq!(pnl.current_value_usd, dec!(200));
        assert_eq!(pnl.net_pnl_usd, dec!(0));
        assert_eq!(pnl.il_pct, dec!(0));
        // Pending fees are shown, but they were earned before the baseline
        assert_eq!(pnl.pending_fees_usd, dec!(7));
        assert_eq!(pnl.fees_usd, dec!(0));
    }

    #[test]
    fn pnl_includes_price_fees_and_il() {
        let mut tracker = PnLTracker::new();
        let start = chrono::Utc::now();
        let mut snapshot = snapshot(2 * SOL, 100 * USDC);
        tracker
            .update(&snapshot, &prices(&snapshot, dec!(50), dec!(1)), start)
            .unwrap();

        // SOL goes up to 60: the position sold part of it on the way
        snapshot.amount_a = SOL;
        snapshot.amount_b = 154 * USDC;
        snapshot.fees_a = SOL / 10;
        let later = start + chrono::Duration::days(10);
        let pnl = tracker
            .update(&snapshot, &prices(&snapshot, dec!(60), dec!(1)), later)
            .unwrap();

        assert_eq!(pnl.current_value_usd, dec!(214));
        assert_eq!(pnl.hodl_value_usd, dec!(220));
        assert_eq!(pnl.il_pct.round_dp(6), dec!(-0.027273));
        assert_eq!(pnl.fees_usd, dec!(6));
        assert_eq!(pnl.net_pnl_usd, dec!(20));
        assert_eq!(pnl.net_pnl_pct, dec!(10));
        assert_eq!(pnl.apy, dec!(365));
    }

    #[test]
    fn a_saved_baseline_keeps_the_pnl_after_a_restart() {
        let mut tracker = PnLTracker::new();
        let start = chrono::Utc::now();
        let mut snapshot = snapshot(SOL, 0);
        snapshot.position.liquidity = u128::MAX;
        let address = snapshot.position.address;
        tracker
            .update(&snapshot, &prices(&snapshot, dec!(50), dec!(1)), start)
            .unwrap();
        let saved = serde_json::to_value(tracker.baseline(&address)).unwrap();

        let mut restarted = PnLTracker::new();
        let baseline = serde_json::from_value(saved).unwrap();
        restarted.restore(HashMap::from([(address, baseline)]));
        let pnl = restarted
            .update(&snapshot, &prices(&snapshot, dec!(60), dec!(1)), start)
            .unwrap();

        assert_eq!(pnl.net_pnl_usd, dec!(10));
        assert_eq!(pnl.tracked_since, Some(start));
    }

    #[test]
    fn collected_fees_still_count() {
        let mut counter = FeeCounter::new(100);

        assert_eq!(counter.update(150), 50);
        assert_eq!(counter.update(0), 50);
        assert_eq!(counter.update(30), 80);
    }

    #[test]
    fn a_liquidity_change_restarts_the_baseline() {
        let mut tracker = PnLTracker::new();
        let mut snapshot = snapshot(SOL, 0);
        let now = chrono::Utc::now();
        tracker
            .update(&snapshot, &prices(&snapshot, dec!(50), dec!(1)), now)
            .unwrap();

        // A deposit is not a profit
        snapshot.amount_a = 3 * SOL;
        snapshot.position.liquidity = 3_000;
        let pnl = tracker
            .update(&snapshot, &prices(&snapshot, dec!(50), dec!(1)), now)
            .unwrap();

        assert_eq!(pnl.entry_value_usd, dec!(150));
        assert_eq!(pnl.net_pnl_usd, dec!(0));
    }

    #[test]
    fn what_a_position_made_is_kept_when_it_ends() {
        let mut tracker = PnLTracker::new();
        let mut snapshot = snapshot(SOL, 0);
        let address = snapshot.position.address;
        let start = chrono::Utc::now();
        let later = start + chrono::Duration::hours(1);
        let usd = |price| prices(&snapshot, price, dec!(1));
        let (cheap, expensive) = (usd(dec!(50)), usd(dec!(60)));
        tracker.update(&snapshot, &cheap, start).unwrap();
        snapshot.fees_b = 2 * USDC;
        tracker.update(&snapshot, &expensive, later).unwrap();

        // Half of it is withdrawn, and then the price goes down
        snapshot.position.liquidity /= 2;
        snapshot.amount_a /= 2;
        snapshot.fees_b = 0;
        tracker.update(&snapshot, &expensive, later).unwrap();
        tracker.update(&snapshot, &cheap, later).unwrap();
        tracker.finish(&address);
        tracker.finish(&address);

        let net: Vec<_> = tracker
            .realized()
            .iter()
            .map(RealizedPnL::net_usd)
            .collect();
        assert_eq!(net, [dec!(12), dec!(-5)]);
        assert_eq!(tracker.realized()[0].until, later);
        assert!(tracker.baseline(&address).is_none());
    }

    #[test]
    fn rewards_count_even_if_their_price_is_missing_for_a_while() {
        let mut tracker = PnLTracker::new();
        let mut snapshot = snapshot(SOL, 0);
        let now = chrono::Utc::now();
        let mint = Pubkey::new_unique();
        let reward = |amount| {
            vec![PositionReward {
                mint,
                decimals: 6,
                amount,
            }]
        };
        let without = prices(&snapshot, dec!(50), dec!(1));
        let mut with = without.clone();
        with.insert(mint, dec!(2));

        snapshot.rewards = reward(USDC);
        tracker.update(&snapshot, &with, now).unwrap();
        snapshot.rewards = reward(4 * USDC);
        for prices in [&with, &without] {
            let pnl = tracker.update(&snapshot, prices, now).unwrap();
            assert_eq!(pnl.pending_rewards_usd, dec!(8));
            assert_eq!((pnl.rewards_usd, pnl.net_pnl_usd), (dec!(6), dec!(6)));
        }
        // They were collected
        snapshot.rewards = reward(0);
        let pnl = tracker.update(&snapshot, &with, now).unwrap();
        assert_eq!(
            (pnl.pending_rewards_usd, pnl.rewards_usd),
            (dec!(0), dec!(6))
        );
    }

    #[test]
    fn snapshots_of_a_node_that_is_behind_are_old() {
        let mut tracker = PnLTracker::new();
        let mut snapshot = snapshot(SOL, 0);
        assert!(!tracker.is_old(&snapshot));
        let usd = prices(&snapshot, dec!(50), dec!(1));
        tracker.update(&snapshot, &usd, chrono::Utc::now()).unwrap();

        assert!(!tracker.is_old(&snapshot));
        snapshot.slot -= 1;
        assert!(tracker.is_old(&snapshot));
    }

    #[test]
    fn baselines_of_older_versions_can_be_read() {
        let mut tracker = PnLTracker::new();
        let snapshot = snapshot(SOL, 0);
        let address = snapshot.position.address;
        let usd = prices(&snapshot, dec!(50), dec!(1));
        tracker.update(&snapshot, &usd, chrono::Utc::now()).unwrap();
        let mut saved = serde_json::to_value(tracker.baseline(&address)).unwrap();
        for field in ["pool", "owner", "rewards", "last"] {
            assert!(saved.as_object_mut().unwrap().remove(field).is_some());
        }

        let old: PnLBaseline = serde_json::from_value(saved).unwrap();

        // It was never valued with this version, so its result is unknown
        assert!(old.realized(address).is_none());
    }

    #[test]
    fn values_that_do_not_fit_are_not_invented() {
        let mut tracker = PnLTracker::new();
        let snapshot = snapshot(u64::MAX, 0);

        let pnl = tracker.update(
            &snapshot,
            &prices(&snapshot, Decimal::MAX, dec!(1)),
            chrono::Utc::now(),
        );

        assert!(pnl.is_none());
    }
}
