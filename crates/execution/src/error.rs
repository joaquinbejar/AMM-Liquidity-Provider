//! Error types for the execution engine.

use clmm_lp_protocols::prelude::describe_error;
use solana_sdk::signature::Signature;
use solana_sdk::transaction::TransactionError;
use thiserror::Error;

/// Reasons why an action did not happen.
#[derive(Debug, Error)]
pub enum ExecutionError {
    /// A limit or a safety check forbids it. Nothing was sent.
    #[error("{0}")]
    NotAllowed(String),
    /// Another operation is changing the same position. Nothing was sent.
    #[error("another operation of this position is running")]
    Busy,
    /// The simulation failed. Nothing was sent.
    #[error("the simulation failed: {0}")]
    Rejected(String),
    /// The transaction was included, but it failed. Only its fee was paid.
    #[error("transaction {0} failed: {reason}", reason = describe_error(.1))]
    Failed(Signature, TransactionError),
    /// The transaction was not included, and it never will be.
    #[error("transaction {0} expired")]
    Expired(Signature),
    /// It is not known yet if the transaction was included.
    #[error("the result of transaction {0} is not known yet")]
    Unknown(Signature),
    /// Any other error. Nothing was sent.
    #[error("{0:#}")]
    Other(#[from] anyhow::Error),
}
