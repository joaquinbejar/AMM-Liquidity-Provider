//! Transaction manager.

use crate::error::ExecutionError;
use crate::operations::as_string;
use crate::wallet::Wallet;
use anyhow::Context;
use clmm_lp_protocols::prelude::{Action, RpcProvider, TransactionEffects, describe_error};
use serde::{Deserialize, Serialize};
use solana_sdk::instruction::Instruction;
use solana_sdk::message::Message;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::{Keypair, Signature};
use solana_sdk::transaction::Transaction;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::sleep;
use tracing::{debug, info, warn};

const COMPUTE_BUDGET: Pubkey =
    Pubkey::from_str_const("ComputeBudget111111111111111111111111111111");

/// Compute units that a transaction can use at most.
const MAX_COMPUTE_UNITS: u32 = 1_400_000;

/// Bytes that a transaction can have at most.
const MAX_TRANSACTION_SIZE: usize = 1232;

/// Blocks to wait after the last valid one, because the nodes behind an RPC URL
/// can be at different heights.
const EXPIRY_MARGIN: u64 = 32;

const MICRO_LAMPORTS: u128 = 1_000_000;

/// Lowest price of a compute unit, in micro-lamports. Many blocks accept
/// transactions without a priority fee, but not when the network is busy.
const MIN_PRIORITY_PRICE: u64 = 10_000;

/// How much to pay for priority, compared with the recent transactions that write
/// in the same accounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriorityLevel {
    /// More than a quarter of them.
    Low,
    /// More than half of them.
    #[default]
    Medium,
    /// More than three quarters of them.
    High,
    /// More than 95% of them.
    Urgent,
}

impl PriorityLevel {
    fn percentile(self) -> usize {
        match self {
            Self::Low => 25,
            Self::Medium => 50,
            Self::High => 75,
            Self::Urgent => 95,
        }
    }
}

/// Configuration for transaction management.
#[derive(Debug, Clone)]
pub struct TransactionConfig {
    /// Priority of the transactions.
    pub priority: PriorityLevel,
    /// Highest priority fee of a transaction.
    pub max_priority_fee_lamports: u64,
    /// Time between checks of a transaction, which is also sent again.
    pub poll_interval: Duration,
    /// Time to wait for a result. After it, the result is unknown.
    pub confirmation_timeout: Duration,
}

impl Default for TransactionConfig {
    fn default() -> Self {
        Self {
            priority: PriorityLevel::default(),
            max_priority_fee_lamports: 1_000_000, // 0.001 SOL
            poll_interval: Duration::from_secs(2),
            confirmation_timeout: Duration::from_secs(180),
        }
    }
}

/// What must be saved before sending a transaction, to find out later if it was
/// included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTransaction {
    /// Signature.
    #[serde(with = "as_string")]
    pub signature: Signature,
    /// It cannot be included after this block height.
    pub last_valid_block_height: u64,
}

/// A signed transaction, not sent yet.
#[derive(Debug)]
pub struct PreparedTransaction {
    transaction: Transaction,
    /// Identification of the transaction.
    pub pending: PendingTransaction,
}

/// Result of a simulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simulation {
    /// Compute units consumed.
    pub compute_units: u64,
}

/// Manages the lifecycle of the transactions.
pub struct TransactionManager {
    provider: Arc<RpcProvider>,
    config: TransactionConfig,
}

impl TransactionManager {
    /// Creates a new transaction manager.
    #[must_use]
    pub fn new(provider: Arc<RpcProvider>, config: TransactionConfig) -> Self {
        Self { provider, config }
    }

    /// Returns the configuration.
    #[must_use]
    pub fn config(&self) -> &TransactionConfig {
        &self.config
    }

    /// Simulates an action. It does not need the keys of the payer.
    ///
    /// # Errors
    /// Returns an error if it would fail.
    pub async fn simulate(
        &self,
        payer: &Pubkey,
        action: &Action,
    ) -> Result<Simulation, ExecutionError> {
        let transaction = Transaction::new_unsigned(message(payer, action, MAX_COMPUTE_UNITS, 0));
        check_size(&transaction)?;
        let result = self.provider.simulate_transaction(&transaction).await?;

        if let Some(error) = result.err {
            let error = describe_error(&error.into());
            // The programs explain the error in their logs
            let logs = result.logs.unwrap_or_default();
            let reason = logs
                .iter()
                .rev()
                .find(|line| line.contains("Error") || line.contains("insufficient"));
            return Err(ExecutionError::Rejected(match reason {
                Some(reason) => format!("{error}: {reason}"),
                None => error,
            }));
        }
        Ok(Simulation {
            compute_units: result.units_consumed.unwrap_or(MAX_COMPUTE_UNITS.into()),
        })
    }

    /// Simulates an action, and signs it with the compute budget that it needs.
    ///
    /// # Errors
    /// Returns an error if it would fail, or if the RPC fails.
    pub async fn prepare(
        &self,
        wallet: &Wallet,
        action: &Action,
    ) -> Result<PreparedTransaction, ExecutionError> {
        self.prepare_again(wallet, action, 0).await
    }

    /// The same as [`Self::prepare`], with twice the priority fee for each previous
    /// failure, within the limit.
    ///
    /// # Errors
    /// The same as [`Self::prepare`].
    pub async fn prepare_again(
        &self,
        wallet: &Wallet,
        action: &Action,
        failures: u32,
    ) -> Result<PreparedTransaction, ExecutionError> {
        let payer = wallet.pubkey();
        let simulation = self.simulate(&payer, action).await?;
        let limit = compute_limit(simulation.compute_units);
        let price = self.priority_price(action, limit, failures).await;

        let (blockhash, last_valid_block_height) = self.provider.get_latest_blockhash().await?;
        let mut transaction = Transaction::new_unsigned(message(&payer, action, limit, price));
        let mut signers: Vec<&Keypair> = vec![wallet.keypair()];
        signers.extend(&action.signers);
        transaction
            .try_sign(&signers, blockhash)
            .context("Cannot sign the transaction")?;
        check_size(&transaction)?;

        debug!(limit, price, "Transaction prepared");
        Ok(PreparedTransaction {
            pending: PendingTransaction {
                signature: transaction.signatures[0],
                last_valid_block_height,
            },
            transaction,
        })
    }

    /// Sends a transaction until there is a result.
    ///
    /// # Errors
    /// Returns [`ExecutionError::Failed`] or [`ExecutionError::Expired`] if it is
    /// safe to try again with another transaction, and [`ExecutionError::Unknown`]
    /// if it is not.
    pub async fn send(
        &self,
        prepared: &PreparedTransaction,
    ) -> Result<TransactionEffects, ExecutionError> {
        info!(signature = %prepared.pending.signature, "Sending transaction");
        self.wait(&prepared.pending, Some(&prepared.transaction))
            .await
    }

    /// Waits for the result of a transaction sent before, maybe by another process.
    ///
    /// # Errors
    /// The same as [`Self::send`].
    pub async fn resolve(
        &self,
        pending: &PendingTransaction,
    ) -> Result<TransactionEffects, ExecutionError> {
        self.wait(pending, None).await
    }

    async fn wait(
        &self,
        pending: &PendingTransaction,
        transaction: Option<&Transaction>,
    ) -> Result<TransactionEffects, ExecutionError> {
        let signature = pending.signature;
        let start = Instant::now();
        while start.elapsed() < self.config.confirmation_timeout {
            // The same signature is never included twice
            if let Some(transaction) = transaction
                && let Err(e) = self.provider.send_transaction(transaction).await
            {
                warn!(signature = %signature, error = %format!("{e:#}"), "Sending failed");
            }
            sleep(self.config.poll_interval).await;

            let status = match self.provider.get_transaction_status(&signature).await {
                Ok(status) => status,
                Err(e) => {
                    warn!(signature = %signature, error = %format!("{e:#}"), "No status");
                    continue;
                }
            };
            match status.result {
                Some(Ok(())) => {
                    info!(signature = %signature, "Transaction confirmed");
                    return match self.provider.get_transaction_effects(&signature).await {
                        Ok(effects) => Ok(effects),
                        Err(e) => {
                            warn!(signature = %signature, error = %format!("{e:#}"), "No details");
                            Err(ExecutionError::Unknown(signature))
                        }
                    };
                }
                Some(Err(error)) => return Err(ExecutionError::Failed(signature, error)),
                None if status.found => {}
                None => {
                    let limit = pending
                        .last_valid_block_height
                        .saturating_add(EXPIRY_MARGIN);
                    if status.block_height > limit {
                        return Err(ExecutionError::Expired(signature));
                    }
                }
            }
        }
        Err(ExecutionError::Unknown(signature))
    }

    /// Price of a compute unit in micro-lamports, within the limit.
    async fn priority_price(&self, action: &Action, compute_limit: u32, failures: u32) -> u64 {
        let mut accounts: Vec<Pubkey> = action
            .instructions
            .iter()
            .flat_map(|ix| &ix.accounts)
            .filter(|meta| meta.is_writable)
            .map(|meta| meta.pubkey)
            .collect();
        accounts.sort_unstable();
        accounts.dedup();
        accounts.truncate(128);

        // Without this information it only takes longer
        let fees = self
            .provider
            .get_priority_fees(&accounts)
            .await
            .unwrap_or_default();
        let max = u128::from(self.config.max_priority_fee_lamports) * MICRO_LAMPORTS
            / u128::from(compute_limit.max(1));
        priority(
            percentile(fees, self.config.priority.percentile()),
            failures,
            u64::try_from(max).unwrap_or(u64::MAX),
        )
    }
}

/// Units used in the simulation, with a margin: the pool can change until then.
fn compute_limit(units: u64) -> u32 {
    let limit = units.saturating_mul(13) / 10 + 10_000;
    u32::try_from(limit)
        .unwrap_or(u32::MAX)
        .min(MAX_COMPUTE_UNITS)
}

fn percentile(mut values: Vec<u64>, percentile: usize) -> u64 {
    values.sort_unstable();
    let index = values.len() * percentile / 100;
    values.get(index).copied().unwrap_or_default()
}

fn priority(recent: u64, failures: u32, max: u64) -> u64 {
    recent
        .max(MIN_PRIORITY_PRICE)
        .saturating_mul(2_u64.saturating_pow(failures))
        .min(max)
}

fn message(payer: &Pubkey, action: &Action, compute_limit: u32, price: u64) -> Message {
    let budget = |kind: u8, value: &[u8]| {
        let data = [&[kind], value].concat();
        Instruction::new_with_bytes(COMPUTE_BUDGET, &data, vec![])
    };
    let mut instructions = vec![
        budget(2, &compute_limit.to_le_bytes()),
        budget(3, &price.to_le_bytes()),
    ];
    instructions.extend(action.instructions.iter().cloned());
    Message::new(&instructions, Some(payer))
}

fn check_size(transaction: &Transaction) -> Result<(), ExecutionError> {
    let signatures = usize::from(transaction.message.header.num_required_signatures);
    let size = 1 + signatures * 64 + transaction.message_data().len();
    if size > MAX_TRANSACTION_SIZE {
        return Err(ExecutionError::Rejected(format!(
            "the transaction has {size} bytes, and the maximum is {MAX_TRANSACTION_SIZE}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compute_budget_goes_first() {
        let payer = Pubkey::new_unique();
        let action = Action {
            instructions: vec![Instruction::new_with_bytes(payer, &[7], vec![])],
            signers: vec![],
        };

        let message = message(&payer, &action, 300_000, 5);

        assert_eq!(message.instructions.len(), 3);
        assert_eq!(message.instructions[0].data, [2, 224, 147, 4, 0]);
        assert_eq!(message.instructions[1].data, [3, 5, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(message.instructions[2].data, [7]);
    }

    #[test]
    fn the_compute_limit_has_a_margin_and_a_maximum() {
        assert_eq!(compute_limit(100_000), 140_000);
        assert_eq!(compute_limit(1_399_999), MAX_COMPUTE_UNITS);
        assert_eq!(compute_limit(u64::MAX), MAX_COMPUTE_UNITS);
    }

    #[test]
    fn priority_is_a_percentile() {
        let fees = vec![5, 1, 4, 2, 3];
        assert_eq!(percentile(fees.clone(), 50), 3);
        assert_eq!(percentile(fees, 95), 5);
        assert_eq!(percentile(vec![], 50), 0);
    }

    #[test]
    fn priority_has_a_minimum_and_grows_with_each_failure() {
        assert_eq!(priority(0, 0, u64::MAX), MIN_PRIORITY_PRICE);
        assert_eq!(priority(50_000, 0, u64::MAX), 50_000);
        assert_eq!(priority(50_000, 2, u64::MAX), 200_000);
        assert_eq!(priority(50_000, 100, 700_000), 700_000);
        assert_eq!(priority(0, 0, 5), 5);
    }

    #[test]
    fn transactions_that_do_not_fit_are_rejected() {
        let payer = Pubkey::new_unique();
        let action = Action {
            instructions: vec![Instruction::new_with_bytes(payer, &[0; 1200], vec![])],
            signers: vec![],
        };
        let transaction = Transaction::new_unsigned(message(&payer, &action, 1, 1));

        assert!(matches!(
            check_size(&transaction),
            Err(ExecutionError::Rejected(_))
        ));
    }
}
