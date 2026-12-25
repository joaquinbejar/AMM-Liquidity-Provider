//! Changes of positions, saved after each step.
//!
//! An operation can need several transactions. Its state is saved before sending
//! each of them, so another process can continue it without repeating anything.

mod operator;
mod ratio;
mod store;
mod types;

pub use operator::{ExecutionGuard, OperationLimits, Operator};
pub use ratio::{SwapPlan, plan_swap};
pub(crate) use ratio::{raw_price, tokens_per_liquidity};
pub use store::{MemoryOperationStore, OperationStore, PoolTotals};
pub use types::{Operation, OperationRequest, OperationStatus, Step};

/// Like [`as_string`], for keys that can be missing.
pub(crate) mod optional_key {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
    use solana_sdk::pubkey::Pubkey;

    pub fn serialize<S: Serializer>(
        key: &Option<Pubkey>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        key.map(|key| key.to_string()).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Pubkey>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|key| key.parse().map_err(D::Error::custom))
            .transpose()
    }
}

/// Serializes keys, signatures and large numbers as strings.
pub(crate) mod as_string {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use std::fmt::Display;
    use std::str::FromStr;

    pub fn serialize<T: Display, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
    where
        T: FromStr<Err: Display>,
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}
