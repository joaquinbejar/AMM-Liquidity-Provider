//! Mainnet accounts used by the tests, see `fixtures/README.md`.

use solana_sdk::account::Account;
use solana_sdk::pubkey::Pubkey;

pub const POOL_ADDRESS: &str = "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE";
pub const POSITION_ADDRESS: &str = "AAoeKzziZn4jfPwwQsxJd9DFinRUPyRgC6wSnXJytiFj";
pub const TICK_ARRAY_LOWER_ADDRESS: &str = "HntmwbDZKDQxRy7W6kSCwcTGimnBxLKbUZgbMpxHh8zU";
pub const TICK_ARRAY_UPPER_ADDRESS: &str = "D2K6pkyd96bv2gG4Y3V2QdnBhLbJJgfZcPjwdE6awfpT";

fn whirlpool_account(data: &[u8]) -> Account {
    Account {
        lamports: 1,
        data: data.to_vec(),
        owner: Pubkey::new_from_array(orca_whirlpools_client::ID.to_bytes()),
        executable: false,
        rent_epoch: 0,
    }
}

pub fn pool() -> Account {
    whirlpool_account(include_bytes!("fixtures/whirlpool.bin"))
}

pub fn position() -> Account {
    whirlpool_account(include_bytes!("fixtures/position.bin"))
}

pub fn tick_array_lower() -> Account {
    whirlpool_account(include_bytes!("fixtures/tick_array_lower.bin"))
}

pub fn tick_array_upper() -> Account {
    whirlpool_account(include_bytes!("fixtures/tick_array_upper.bin"))
}

/// A minimal mint account.
pub fn mint(decimals: u8) -> Account {
    let mut data = vec![0; 82];
    data[44] = decimals;
    Account {
        data,
        ..Account::default()
    }
}
