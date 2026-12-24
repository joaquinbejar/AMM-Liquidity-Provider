//! Execution error types.

use thiserror::Error;

/// Errors raised by the execution layer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecutionError {
    /// The operation has no on-chain implementation yet.
    ///
    /// Callers must treat this as a failure: nothing was sent to the network.
    #[error("{0} is not implemented: no transaction was sent")]
    NotImplemented(&'static str),
}
