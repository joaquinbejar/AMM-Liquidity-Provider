//! Orca Whirlpool position reader.
//!
//! Reads position state from on-chain accounts.

use super::account::{decode_position, decode_tick_array, decode_whirlpool};
use super::pool_reader::{WhirlpoolState, rewards};
use crate::rpc::RpcProvider;
use anyhow::{Context, Result, anyhow, ensure};
use orca_whirlpools_client::{Position, TickArray, get_position_address, get_tick_array_address};
use orca_whirlpools_core::{
    TickArrayFacade, TickFacade, collect_fees_quote, collect_rewards_quote,
    get_tick_array_start_tick_index, get_tick_index_in_array, is_tick_index_in_bounds,
    try_get_token_estimates_from_liquidity,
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
        token_amounts(
            self.liquidity,
            sqrt_price,
            (self.tick_lower, self.tick_upper),
        )
    }
}

/// Calculates the tokens that some liquidity is worth at a price (Q64.64), rounded
/// down.
///
/// # Errors
/// Returns an error if the ticks are out of bounds or an amount overflows.
pub fn token_amounts(
    liquidity: u128,
    sqrt_price: u128,
    (tick_lower, tick_upper): (i32, i32),
) -> Result<(u64, u64)> {
    ensure!(
        is_tick_index_in_bounds(tick_lower)
            && is_tick_index_in_bounds(tick_upper)
            && tick_lower < tick_upper,
        "Invalid tick range: [{tick_lower}, {tick_upper}]"
    );
    try_get_token_estimates_from_liquidity(liquidity, sqrt_price, tick_lower, tick_upper, false)
        .map_err(|e| anyhow!("Failed to calculate token amounts: {e}"))
}

/// Token programs that can hold a position NFT.
const TOKEN_PROGRAMS: [&str; 2] = [
    "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
    "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
];

/// Accounts per `getMultipleAccounts` request.
const MAX_ACCOUNTS: usize = 100;

/// Account with the slot and the time of the chain.
const CLOCK: Pubkey = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");

/// Offset of the decimals in a mint account, for both token programs.
const MINT_DECIMALS_OFFSET: usize = 44;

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
    /// Decimals of token A.
    pub decimals_a: u8,
    /// Decimals of token B.
    pub decimals_b: u8,
    /// Uncollected rewards, one for each reward of the pool.
    pub rewards: Vec<PositionReward>,
    /// Slot when it was read. An RPC node can be behind another one.
    pub slot: u64,
}

/// Uncollected reward of a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionReward {
    /// Mint of the token.
    pub mint: Pubkey,
    /// Decimals of the token.
    pub decimals: u8,
    /// Uncollected amount.
    pub amount: u64,
}

impl PositionSnapshot {
    /// Builds a snapshot from accounts read at the same slot.
    fn from_accounts(address: Pubkey, accounts: &[Account]) -> Result<Self> {
        let [
            position,
            pool,
            tick_array_lower,
            tick_array_upper,
            mint_a,
            mint_b,
            clock,
            reward_mints @ ..,
        ] = accounts
        else {
            return Err(anyhow!("Unexpected number of accounts"));
        };

        let position = decode_position(position)?;
        let whirlpool = decode_whirlpool(pool)?;
        let spacing = whirlpool.tick_spacing;

        let tick_lower = find_tick(tick_array_lower, position.tick_lower_index, spacing)?;
        let tick_upper = find_tick(tick_array_upper, position.tick_upper_index, spacing)?;

        let on_chain = OnChainPosition::from_position(&position, address);
        let state = WhirlpoolState::from_whirlpool(&whirlpool, &on_chain.pool.to_string());
        let (amount_a, amount_b) = on_chain.token_amounts(state.sqrt_price)?;

        // With the clock of this machine, the rewards could go down later
        let (slot, now) = slot_and_time(clock)?;
        let now = now.max(whirlpool.reward_last_updated_timestamp);
        let owed = collect_rewards_quote(
            whirlpool.clone().into(),
            position.clone().into(),
            tick_lower,
            tick_upper,
            now,
            None,
            None,
            None,
        )
        .map_err(|e| anyhow!("Failed to calculate pending rewards: {e}"))?;
        let rewards = rewards(&whirlpool)
            .zip(reward_mints)
            .map(|((index, info), mint)| {
                Ok(PositionReward {
                    mint: Pubkey::new_from_array(info.mint.to_bytes()),
                    decimals: mint_decimals(mint)?,
                    amount: owed.rewards[index].rewards_owed,
                })
            })
            .collect::<Result<_>>()?;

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
            decimals_a: mint_decimals(mint_a)?,
            decimals_b: mint_decimals(mint_b)?,
            rewards,
            slot,
        })
    }
}

/// Reads the slot and the Unix time of the clock account.
fn slot_and_time(clock: &Account) -> Result<(u64, u64)> {
    let number = |offset: usize| {
        let bytes = clock.data.get(offset..offset + 8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    };
    number(0).zip(number(32)).context("Malformed clock account")
}

/// Reads the decimals of a mint account.
pub(crate) fn mint_decimals(account: &Account) -> Result<u8> {
    account
        .data
        .get(MINT_DECIMALS_OFFSET)
        .copied()
        .context("Malformed mint account")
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

/// Derives the address of the position that belongs to an NFT.
pub(crate) fn position_address(mint: &Pubkey) -> Result<Pubkey> {
    let (address, _) = get_position_address(&mint.to_bytes().into(), None)
        .map_err(|_| anyhow!("No position address for mint {mint}"))?;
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
        let whirlpool = decode_whirlpool(&self.provider.get_account(&pool).await?)?;
        let spacing = whirlpool.tick_spacing;
        ensure!(spacing > 0, "Pool {pool} has no tick spacing");

        let mut addresses = vec![
            *position_address,
            pool,
            tick_array_address(&pool, position.tick_lower_index, spacing)?,
            tick_array_address(&pool, position.tick_upper_index, spacing)?,
            Pubkey::new_from_array(whirlpool.token_mint_a.to_bytes()),
            Pubkey::new_from_array(whirlpool.token_mint_b.to_bytes()),
            CLOCK,
        ];
        let reward_mints = rewards(&whirlpool).map(|(_, info)| info.mint.to_bytes());
        addresses.extend(reward_mints.map(Pubkey::new_from_array));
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

        PositionSnapshot::from_accounts(*position_address, &accounts)
    }

    /// Finds the positions of a wallet by the NFTs it holds.
    ///
    /// Positions inside bundles are not included.
    ///
    /// # Errors
    /// Returns an error if the RPC fails. It never returns a partial list.
    pub async fn get_positions_by_owner(&self, owner: &Pubkey) -> Result<Vec<Pubkey>> {
        let mut candidates = Vec::new();
        for program in TOKEN_PROGRAMS {
            let program = Pubkey::from_str(program).context("Invalid token program")?;
            for token in self.provider.get_token_balances(owner, &program).await? {
                if token.amount == 1 && token.decimals == 0 {
                    candidates.push(position_address(&token.mint)?);
                }
            }
        }

        // Other NFTs give addresses without a position account
        let mut positions = Vec::new();
        for chunk in candidates.chunks(MAX_ACCOUNTS) {
            let accounts = self.provider.get_multiple_accounts(chunk).await?;
            for (address, account) in chunk.iter().zip(accounts) {
                if account.is_some_and(|a| decode_position(&a).is_ok()) {
                    positions.push(*address);
                }
            }
        }

        debug!(owner = %owner, count = positions.len(), "Found positions");

        Ok(positions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::fixtures;

    fn clock(slot: u64, time: u64) -> Account {
        let mut data = vec![0; 40];
        data[..8].copy_from_slice(&slot.to_le_bytes());
        data[32..].copy_from_slice(&time.to_le_bytes());
        Account {
            data,
            ..Account::default()
        }
    }

    fn snapshot() -> PositionSnapshot {
        PositionSnapshot::from_accounts(
            Pubkey::from_str(fixtures::POSITION_ADDRESS).unwrap(),
            &[
                fixtures::position(),
                fixtures::pool(),
                fixtures::tick_array_lower(),
                fixtures::tick_array_upper(),
                fixtures::mint(9),
                fixtures::mint(6),
                clock(77, 0),
                fixtures::mint(6),
            ],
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
        assert_eq!((snapshot.decimals_a, snapshot.decimals_b), (9, 6));
        // The pool had one reward, that ended before this position was opened
        assert_eq!(snapshot.pool.rewards.len(), 1);
        assert_eq!(snapshot.rewards.len(), 1);
        assert_eq!(snapshot.rewards[0].mint, snapshot.pool.rewards[0].mint);
        assert_eq!(snapshot.rewards[0].amount, 0);
        assert_eq!(snapshot.slot, 77);
        assert_eq!(slot_and_time(&clock(5, 6)).unwrap(), (5, 6));
    }

    #[test]
    fn position_address_comes_from_its_nft() {
        let address = position_address(&snapshot().position.mint).unwrap();
        assert_eq!(address.to_string(), fixtures::POSITION_ADDRESS);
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
