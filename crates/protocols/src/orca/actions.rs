//! Builds the instructions that change positions, with the official Orca SDK.
//!
//! Every action has a slippage limit, and nothing here signs or sends.

use super::position_reader::position_address;
use crate::rpc::RpcProvider;
use anyhow::{Context, Result, anyhow};
use orca_rpc_client::client_error::ClientError;
use orca_rpc_client::nonblocking::rpc_client::RpcClient;
use orca_rpc_client::rpc_config::CommitmentConfig;
use orca_whirlpools::{
    ClosePositionConfig, DecreaseLiquidityConfig, DecreaseLiquidityParam, HarvestPositionConfig,
    IncreaseLiquidityConfig, IncreaseLiquidityParam, OpenPositionWithTickBoundsConfig, SwapConfig,
    SwapQuote, SwapType, close_position_instructions, decrease_liquidity_instructions,
    harvest_position_instructions, increase_liquidity_instructions,
    open_position_instructions_with_tick_bounds, swap_instructions,
};
use orca_whirlpools_client::{ClosePosition, ClosePositionWithTokenExtensions};
use solana_sdk::instruction::{AccountMeta, Instruction};
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Keypair;
use std::sync::Arc;
use tracing::warn;

/// Attempts of each build, changing the RPC endpoint.
const ATTEMPTS: u32 = 3;

const TOKEN_2022_PROGRAM: Pubkey =
    Pubkey::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

const ASSOCIATED_TOKEN_PROGRAM: Pubkey =
    Pubkey::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

/// Instructions of one transaction.
#[derive(Debug, Default)]
pub struct Action {
    /// Instructions, in order.
    pub instructions: Vec<Instruction>,
    /// Temporary keys that must sign too, besides the wallet.
    pub signers: Vec<Keypair>,
}

/// A new position.
#[derive(Debug)]
pub struct OpenAction {
    /// What to send.
    pub action: Action,
    /// Address that the position will have.
    pub position: Pubkey,
    /// Lamports spent in creating accounts.
    pub rent: u64,
}

/// A swap.
#[derive(Debug)]
pub struct SwapAction {
    /// What to send.
    pub action: Action,
    /// Expected amount of the other token.
    pub estimated_out: u64,
    /// The transaction fails if it would give less than this.
    pub min_out: u64,
}

/// Builder of the actions of a wallet.
pub struct WhirlpoolActions {
    provider: Arc<RpcProvider>,
}

impl WhirlpoolActions {
    /// Creates a builder.
    #[must_use]
    pub fn new(provider: Arc<RpcProvider>) -> Self {
        Self { provider }
    }

    /// Opens a position with as much of both tokens as the range admits.
    ///
    /// # Errors
    /// Returns an error if the range is not valid or the RPC fails.
    pub async fn open(
        &self,
        owner: &Pubkey,
        pool: &Pubkey,
        (tick_lower, tick_upper): (i32, i32),
        (max_a, max_b): (u64, u64),
        slippage_bps: u16,
    ) -> Result<OpenAction> {
        let built = build!(self, |rpc| {
            open_position_instructions_with_tick_bounds(
                rpc,
                key(pool),
                tick_lower,
                tick_upper,
                IncreaseLiquidityParam {
                    token_max_a: max_a,
                    token_max_b: max_b,
                },
                OpenPositionWithTickBoundsConfig {
                    slippage_tolerance_bps: Some(slippage_bps),
                    funder: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        })
        .context("Cannot open the position")?;
        let mint = Pubkey::new_from_array(built.position_mint.to_bytes());
        Ok(OpenAction {
            action: action!(built),
            position: position_address(&mint)?,
            rent: built.initialization_cost,
        })
    }

    /// Adds as much of both tokens as the range admits.
    ///
    /// # Errors
    /// Returns an error if the position does not exist or the RPC fails.
    pub async fn increase(
        &self,
        owner: &Pubkey,
        mint: &Pubkey,
        (max_a, max_b): (u64, u64),
        slippage_bps: u16,
    ) -> Result<Action> {
        let built = build!(self, |rpc| {
            increase_liquidity_instructions(
                rpc,
                key(mint),
                IncreaseLiquidityParam {
                    token_max_a: max_a,
                    token_max_b: max_b,
                },
                IncreaseLiquidityConfig {
                    slippage_tolerance_bps: Some(slippage_bps),
                    authority: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        })
        .context("Cannot increase the liquidity")?;
        Ok(action!(built))
    }

    /// Removes part of the liquidity.
    ///
    /// # Errors
    /// Returns an error if the position has less liquidity or the RPC fails.
    pub async fn decrease(
        &self,
        owner: &Pubkey,
        mint: &Pubkey,
        liquidity: u128,
        slippage_bps: u16,
    ) -> Result<Action> {
        let built = build!(self, |rpc| {
            decrease_liquidity_instructions(
                rpc,
                key(mint),
                DecreaseLiquidityParam::Liquidity(liquidity),
                DecreaseLiquidityConfig {
                    slippage_tolerance_bps: Some(slippage_bps),
                    authority: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        })
        .context("Cannot decrease the liquidity")?;
        Ok(action!(built))
    }

    /// Collects the fees and the rewards.
    ///
    /// # Errors
    /// Returns an error if the position does not exist or the RPC fails.
    pub async fn collect(&self, owner: &Pubkey, mint: &Pubkey) -> Result<Action> {
        let built = build!(self, |rpc| {
            harvest_position_instructions(
                rpc,
                key(mint),
                HarvestPositionConfig {
                    authority: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        })
        .context("Cannot collect the fees")?;
        Ok(action!(built))
    }

    /// Removes all the liquidity, collects everything and closes the position, in
    /// a single transaction.
    ///
    /// # Errors
    /// Returns an error if the position does not exist or the RPC fails.
    pub async fn close(&self, owner: &Pubkey, mint: &Pubkey, slippage_bps: u16) -> Result<Action> {
        let built = build!(self, |rpc| {
            close_position_instructions(
                rpc,
                key(mint),
                ClosePositionConfig {
                    slippage_tolerance_bps: Some(slippage_bps),
                    authority: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        });
        match built {
            Ok(built) => Ok(action!(built)),
            // The SDK does not support positions without any token
            Err(e) if e.to_string().contains("owner account not found") => {
                self.close_empty(owner, mint).await
            }
            Err(e) => Err(e.context("Cannot close the position")),
        }
    }

    /// Closes a position without tokens. The program rejects it if it has any.
    async fn close_empty(&self, owner: &Pubkey, mint: &Pubkey) -> Result<Action> {
        let program = self.provider.get_account(mint).await?.owner;
        let (token_account, _) = Pubkey::find_program_address(
            &[owner.as_ref(), program.as_ref(), mint.as_ref()],
            &ASSOCIATED_TOKEN_PROGRAM,
        );
        let position = position_address(mint)?;
        let instruction = if program == TOKEN_2022_PROGRAM {
            instruction!(
                ClosePositionWithTokenExtensions {
                    position_authority: key(owner),
                    receiver: key(owner),
                    position: key(&position),
                    position_mint: key(mint),
                    position_token_account: key(&token_account),
                    token2022_program: key(&program),
                }
                .instruction()
            )
        } else {
            instruction!(
                ClosePosition {
                    position_authority: key(owner),
                    receiver: key(owner),
                    position: key(&position),
                    position_mint: key(mint),
                    position_token_account: key(&token_account),
                    token_program: key(&program),
                }
                .instruction()
            )
        };
        Ok(Action {
            instructions: vec![instruction],
            signers: vec![],
        })
    }

    /// Swaps an exact amount of a token of the pool for the other one.
    ///
    /// # Errors
    /// Returns an error if the pool has not enough liquidity or the RPC fails.
    pub async fn swap(
        &self,
        owner: &Pubkey,
        pool: &Pubkey,
        mint_in: &Pubkey,
        amount_in: u64,
        slippage_bps: u16,
    ) -> Result<SwapAction> {
        let built = build!(self, |rpc| {
            swap_instructions(
                rpc,
                key(pool),
                amount_in,
                key(mint_in),
                SwapType::ExactIn,
                SwapConfig {
                    slippage_tolerance_bps: Some(slippage_bps),
                    signer: Some(key(owner)),
                    whirlpool_deployment: None,
                },
            )
        })
        .context("Cannot swap")?;
        let (estimated_out, min_out) = match &built.quote {
            SwapQuote::ExactIn(quote) => (quote.token_est_out, quote.token_min_out),
            SwapQuote::ExactOut(quote) => (quote.token_out, quote.token_out),
        };
        Ok(SwapAction {
            action: action!(built),
            estimated_out,
            min_out,
        })
    }
}

/// Converts a key to the version of Solana that the SDK uses.
fn key<K: From<[u8; 32]>>(key: &Pubkey) -> K {
    K::from(key.to_bytes())
}

/// Runs a builder of the SDK, changing the endpoint when the RPC fails. A macro,
/// because futures of closures that borrow cannot be sent to other threads. The
/// futures of the SDK are too big for the stack.
macro_rules! build {
    ($self:ident, |$rpc:ident| $builder:expr) => {
        async {
            let mut attempt = 1;
            loop {
                // By default it would not see what the last transaction changed
                let client = RpcClient::new_with_timeout_and_commitment(
                    $self.provider.current_endpoint().await,
                    $self.provider.timeout(),
                    CommitmentConfig::confirmed(),
                );
                let $rpc = &client;
                let (error, rpc_failed) = match Box::pin($builder).await {
                    Ok(built) => break Ok(built),
                    Err(e) => (anyhow!("{e}"), e.is::<ClientError>()),
                };
                if !rpc_failed || attempt == ATTEMPTS {
                    break Err(error);
                }
                warn!(attempt, "RPC request failed while building a transaction");
                $self.provider.rotate_endpoint().await;
                attempt += 1;
            }
        }
        .await
    };
}
use build;

/// Converts an instruction of the SDK. A macro, because the types of the SDK are
/// private to its version of Solana.
macro_rules! instruction {
    ($ix:expr) => {{
        let ix = $ix;
        Instruction {
            program_id: Pubkey::new_from_array(ix.program_id.to_bytes()),
            accounts: ix
                .accounts
                .iter()
                .map(|meta| AccountMeta {
                    pubkey: Pubkey::new_from_array(meta.pubkey.to_bytes()),
                    is_signer: meta.is_signer,
                    is_writable: meta.is_writable,
                })
                .collect(),
            data: ix.data.clone(),
        }
    }};
}
use instruction;

/// Converts the instructions and signers of the SDK.
macro_rules! action {
    ($built:expr) => {
        Action {
            instructions: $built
                .instructions
                .iter()
                .map(|ix| instruction!(ix))
                .collect(),
            signers: $built
                .additional_signers
                .iter()
                .map(|signer| Keypair::new_from_array(*signer.secret_bytes()))
                .collect(),
        }
    };
}
use action;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_can_be_built_in_any_thread() {
        fn assert_send(_: impl Send) {}
        let actions = WhirlpoolActions::new(Arc::new(RpcProvider::localhost()));
        let (a, b, c) = (Pubkey::default(), Pubkey::default(), Pubkey::default());

        assert_send(actions.open(&a, &b, (0, 1), (1, 1), 50));
        assert_send(actions.close(&a, &b, 50));
        assert_send(actions.swap(&a, &b, &c, 1, 50));
    }
}
