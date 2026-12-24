//! Orca Whirlpools adapter.
//!
//! Accounts are decoded with the official `orca_whirlpools_client` and the math
//! comes from `orca_whirlpools_core`. The client uses older Solana types than
//! this workspace, so its types never leave this module.

/// Validated decoding of on-chain accounts.
pub mod account;
/// Instructions that change positions.
pub mod actions;
/// Pool reader for on-chain state.
pub mod pool_reader;
/// Position reader for on-chain state.
pub mod position_reader;

#[cfg(test)]
pub(crate) mod fixtures;
