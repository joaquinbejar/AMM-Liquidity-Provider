//! Real-time updates of accounts.
//!
//! They only bring forward the next read of the monitor: polling is what keeps the
//! state right if an update is lost.

mod account_listener;

pub use account_listener::*;
