//! Orca Whirlpool position reader.
//!
//! Reads position state from on-chain accounts.

use super::account::{decode_position, decode_tick_array, decode_whirlpool};
use super::pool_reader::WhirlpoolState;
use crate::rpc::RpcProvider;
use anyhow::{Context, Result, anyhow, ensure};
use orca_whirlpools_client::{Position, TickArray, get_tick_array_address};
use orca_whirlpools_core::{
    TickArrayFacade, TickFacade, collect_fees_quote, get_tick_array_start_tick_index,
    get_tick_index_in_array, is_tick_index_in_bounds, try_get_token_estimates_from_liquidity,
};
use solana_sdk::account::Account;
use solana_sdk::pubkey::Pubkey;
use std::str::FromStr;
use std::sync::Arc;
use tracing::{debug, info};

/// Position state from on-chain data.
#[derive(Debug, Clone)]
pub struct OnChainPosition {
    /// Position address.
    pub address: Pubkey,
    /// Pool address.
    pub pool: Pubkey,
    /// Mint of the NFT that owns the position.
    pub mint: Pubkey,
    /// Wallet that holds the NFT, if known. The position account does not store it.
    pub owner: Option<Pubkey>,
    /// Lower tick.
    pub tick_lower: i32,
    /// Upper tick.
    pub tick_upper: i32,
    /// Liquidity amount.
    pub liquidity: u128,
    /// Fee growth inside for token A.
    pub fee_growth_inside_a: u128,
    /// Fee growth inside for token B.
    pub fee_growth_inside_b: u128,
    /// Fees of token A at the last checkpoint. See [`PositionSnapshot`] for the current ones.
    pub fees_owed_a: u64,
    /// Fees of token B at the last checkpoint. See [`PositionSnapshot`] for the current ones.
    pub fees_owed_b: u64,
}

impl OnChainPosition {
    fn from_position(position: &Position, address: Pubkey) -> Self {
        Self {
            address,
            pool: Pubkey::new_from_array(position.whirlpool.to_bytes()),
            mint: Pubkey::new_from_array(position.position_mint.to_bytes()),
            owner: None,
            tick_lower: position.tick_lower_index,
            tick_upper: position.tick_upper_index,
            liquidity: position.liquidity,
            fee_growth_inside_a: position.fee_growth_checkpoint_a,
            fee_growth_inside_b: position.fee_growth_checkpoint_b,
            fees_owed_a: position.fee_owed_a,
            fees_owed_b: position.fee_owed_b,
        }
    }

    /// Calculates the tokens that the liquidity is worth at a price (Q64.64).
    ///
    /// Amounts are rounded down, like in a withdrawal.
    ///
    /// # Errors
    /// Returns an error if the ticks are out of bounds or an amount overflows.
    pub fn token_amounts(&self, sqrt_price: u128) -> Result<(u64, u64)> {
        ensure!(
            is_tick_index_in_bounds(self.tick_lower)
                && is_tick_index_in_bounds(self.tick_upper)
                && self.tick_lower < self.tick_upper,
            "Invalid tick range: [{}, {}]",
            self.tick_lower,
            self.tick_upper
        );
        try_get_token_estimates_from_liquidity(
            self.liquidity,
            sqrt_price,
            self.tick_lower,
            self.tick_upper,
            false,
        )
        .map_err(|e| anyhow!("Failed to calculate token amounts: {e}"))
    }
}

/// A position and its pool, read at the same slot.
#[derive(Debug, Clone)]
pub struct PositionSnapshot {
    /// Position state.
    pub position: OnChainPosition,
    /// Pool state.
    pub pool: WhirlpoolState,
    /// Token A in the position, without fees.
    pub amount_a: u64,
    /// Token B in the position, without fees.
    pub amount_b: u64,
    /// Uncollected fees in token A.
    ///
    /// Transfer fees of Token-2022 mints are not discounted.
    pub fees_a: u64,
    /// Uncollected fees in token B.
    pub fees_b: u64,
}

impl PositionSnapshot {
    /// Builds a snapshot from accounts read at the same slot.
    fn from_accounts(
        address: Pubkey,
        position: &Account,
        pool: &Account,
        tick_array_lower: &Account,
        tick_array_upper: &Account,
    ) -> Result<Self> {
        let position = decode_position(position)?;
        let whirlpool = decode_whirlpool(pool)?;
        let spacing = whirlpool.tick_spacing;

        let tick_lower = find_tick(tick_array_lower, position.tick_lower_index, spacing)?;
        let tick_upper = find_tick(tick_array_upper, position.tick_upper_index, spacing)?;

        let on_chain = OnChainPosition::from_position(&position, address);
        let state = WhirlpoolState::from_whirlpool(&whirlpool, &on_chain.pool.to_string());
        let (amount_a, amount_b) = on_chain.token_amounts(state.sqrt_price)?;

        let fees = collect_fees_quote(
            whirlpool.into(),
            position.into(),
            tick_lower,
            tick_upper,
            None,
            None,
        )
        .map_err(|e| anyhow!("Failed to calculate pending fees: {e}"))?;

        Ok(Self {
            position: on_chain,
            pool: state,
            amount_a,
            amount_b,
            fees_a: fees.fee_owed_a,
            fees_b: fees.fee_owed_b,
        })
    }
}

/// Finds a tick in its tick array.
fn find_tick(account: &Account, tick: i32, spacing: u16) -> Result<TickFacade> {
    let array: TickArrayFacade = match decode_tick_array(account)? {
        TickArray::FixedTickArray(array) => array.into(),
        TickArray::DynamicTickArray(array) => array.into(),
    };
    let index = get_tick_index_in_array(tick, array.start_tick_index, spacing)
        .map_err(|e| anyhow!("Tick {tick}: {e}"))?;
    Ok(array.ticks[index as usize])
}

/// Derives the address of the tick array that holds a tick.
fn tick_array_address(pool: &Pubkey, tick: i32, spacing: u16) -> Result<Pubkey> {
    let start = get_tick_array_start_tick_index(tick, spacing);
    let (address, _) = get_tick_array_address(&pool.to_bytes().into(), start, None)
        .map_err(|_| anyhow!("No tick array address for tick {tick}"))?;
    Ok(Pubkey::new_from_array(address.to_bytes()))
}

/// Reads Orca Whirlpool positions from on-chain.
pub struct PositionReader {
    /// RPC provider.
    provider: Arc<RpcProvider>,
}

impl PositionReader {
    /// Creates a new position reader.
    pub fn new(provider: Arc<RpcProvider>) -> Self {
        Self { provider }
    }

    /// Gets a position by its address.
    ///
    /// # Errors
    /// Returns an error if the account cannot be read or is not a position.
    pub async fn get_position(&self, position_address: &str) -> Result<OnChainPosition> {
        let pubkey = Pubkey::from_str(position_address).context("Invalid position address")?;

        info!(position = position_address, "Fetching position state");

        let account = self.provider.get_account(&pubkey).await?;
        let position = OnChainPosition::from_position(&decode_position(&account)?, pubkey);

        debug!(
            liquidity = %position.liquidity,
            tick_lower = position.tick_lower,
            tick_upper = position.tick_upper,
            "Parsed position state"
        );

        Ok(position)
    }

    /// Gets a position with its pool, token amounts and pending fees.
    ///
    /// # Errors
    /// Returns an error if any account is missing or invalid.
    pub async fn get_snapshot(&self, position_address: &Pubkey) -> Result<PositionSnapshot> {
        // These two reads only locate the accounts: all of them are read again together
        let position = decode_position(&self.provider.get_account(position_address).await?)?;
        let pool = Pubkey::new_from_array(position.whirlpool.to_bytes());
        let spacing = decode_whirlpool(&self.provider.get_account(&pool).await?)?.tick_spacing;
        ensure!(spacing > 0, "Pool {pool} has no tick spacing");

        let addresses = [
            *position_address,
            pool,
            tick_array_address(&pool, position.tick_lower_index, spacing)?,
            tick_array_address(&pool, position.tick_upper_index, spacing)?,
        ];
        let accounts = self
            .provider
            .get_multiple_accounts(&addresses)
            .await?
            .into_iter()
            .zip(addresses)
            .map(|(account, address)| {
                account.with_context(|| format!("Account not found: {address}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let [position, pool, lower, upper] = accounts.as_slice() else {
            return Err(anyhow!("Unexpected number of accounts"));
        };

        PositionSnapshot::from_accounts(*position_address, position, pool, lower, upper)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::fixtures;

    fn snapshot() -> PositionSnapshot {
        PositionSnapshot::from_accounts(
            Pubkey::from_str(fixtures::POSITION_ADDRESS).unwrap(),
            &fixtures::position(),
            &fixtures::pool(),
            &fixtures::tick_array_lower(),
            &fixtures::tick_array_upper(),
        )
        .unwrap()
    }

    // The expected values were calculated outside Rust, with 80 digits
    #[test]
    fn mainnet_position_amounts_and_fees() {
        let snapshot = snapshot();

        assert_eq!(snapshot.position.pool.to_string(), fixtures::POOL_ADDRESS);
        assert_eq!(snapshot.position.liquidity, 96_301_868_898);
        assert_eq!(snapshot.position.tick_lower, -29920);
        assert_eq!(snapshot.position.tick_upper, -27512);
        assert_eq!(snapshot.amount_a, 12_905_974_355);
        assert_eq!(snapshot.amount_b, 1_963_228_037);
        assert_eq!(snapshot.fees_a, 198_876_097);
        assert_eq!(snapshot.fees_b, 11_645_205);
    }

    #[test]
    fn tick_array_addresses_match_mainnet() {
        let pool = Pubkey::from_str(fixtures::POOL_ADDRESS).unwrap();

        for (tick, expected) in [
            (-29920, fixtures::TICK_ARRAY_LOWER_ADDRESS),
            (-27512, fixtures::TICK_ARRAY_UPPER_ADDRESS),
        ] {
            let address = tick_array_address(&pool, tick, 4).unwrap();
            assert_eq!(address.to_string(), expected);
        }
    }

    #[test]
    fn a_tick_outside_the_array_is_an_error() {
        assert!(find_tick(&fixtures::tick_array_lower(), -27512, 4).is_err());
    }

    #[test]
    fn out_of_range_positions_hold_a_single_token() {
        let position = snapshot().position;
        let sqrt_price = orca_whirlpools_core::tick_index_to_sqrt_price;

        let (a, b) = position.token_amounts(sqrt_price(-30000)).unwrap();
        assert!(a > 0 && b == 0);
        let (a, b) = position.token_amounts(sqrt_price(-27000)).unwrap();
        assert!(a == 0 && b > 0);
    }

    #[test]
    fn overflows_and_invalid_ranges_are_errors() {
        let mut position = snapshot().position;
        position.liquidity = u128::MAX;
        assert!(position.token_amounts(1 << 64).is_err());

        position.liquidity = 1;
        position.tick_upper = position.tick_lower;
        assert!(position.token_amounts(1 << 64).is_err());
    }
}
