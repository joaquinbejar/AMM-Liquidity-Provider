use primitive_types::U256;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Represents a raw token amount, without decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TokenAmount(pub U256);

impl TokenAmount {
    /// Creates a new TokenAmount.
    pub fn new(amount: impl Into<U256>) -> Self {
        Self(amount.into())
    }

    /// Creates a zero TokenAmount.
    pub fn zero() -> Self {
        Self(U256::zero())
    }

    /// Returns the amount as U256.
    pub fn as_u256(&self) -> U256 {
        self.0
    }
}

impl From<u64> for TokenAmount {
    fn from(v: u64) -> Self {
        Self(U256::from(v))
    }
}

impl From<u128> for TokenAmount {
    fn from(v: u128) -> Self {
        Self(U256::from(v))
    }
}

impl fmt::Display for TokenAmount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
