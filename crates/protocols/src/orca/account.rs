//! Validated decoding of Whirlpool accounts.

use orca_whirlpools_client::{
    ID, POSITION_DISCRIMINATOR, Position, TickArray, WHIRLPOOL_DISCRIMINATOR, Whirlpool,
};
use solana_sdk::account::Account;
use solana_sdk::instruction::InstructionError;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::transaction::TransactionError;
use thiserror::Error;

/// Reasons to reject an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccountError {
    /// The account belongs to another program.
    #[error("account is not owned by the Whirlpool program (owner: {0})")]
    WrongOwner(Pubkey),
    /// The account is of another type.
    #[error("account is not a {0}")]
    WrongType(&'static str),
    /// The data does not match the layout of its type.
    #[error("malformed {0} account")]
    Malformed(&'static str),
}

fn check_owner(account: &Account) -> Result<(), AccountError> {
    if account.owner.to_bytes() != ID.to_bytes() {
        return Err(AccountError::WrongOwner(account.owner));
    }
    Ok(())
}

fn check(account: &Account, kind: &'static str, discriminator: &[u8]) -> Result<(), AccountError> {
    check_owner(account)?;
    if !account.data.starts_with(discriminator) {
        return Err(AccountError::WrongType(kind));
    }
    Ok(())
}

pub(crate) fn decode_whirlpool(account: &Account) -> Result<Whirlpool, AccountError> {
    check(account, "pool", &WHIRLPOOL_DISCRIMINATOR)?;
    Whirlpool::from_bytes(&account.data).map_err(|_| AccountError::Malformed("pool"))
}

pub(crate) fn decode_position(account: &Account) -> Result<Position, AccountError> {
    check(account, "position", &POSITION_DISCRIMINATOR)?;
    Position::from_bytes(&account.data).map_err(|_| AccountError::Malformed("position"))
}

/// Decodes a tick array. The client checks both of its discriminators.
pub(crate) fn decode_tick_array(account: &Account) -> Result<TickArray, AccountError> {
    check_owner(account)?;
    TickArray::from_bytes(&account.data).map_err(|_| AccountError::Malformed("tick array"))
}

/// Describes the error of a transaction, with the meaning of the errors of the
/// Whirlpool program.
#[must_use]
pub fn describe_error(error: &TransactionError) -> String {
    let program = match error {
        TransactionError::InstructionError(_, InstructionError::Custom(code)) => {
            // The client does not export its list of errors
            match code {
                6005 => Some("the position is not empty"),
                6012 => Some("the amounts are not enough for any liquidity"),
                6017 | 6018 | 6036 | 6037 | 6069 => Some("the price moved more than the slippage"),
                6035 => Some("there is nothing to swap"),
                6059 => Some("the position is locked"),
                _ => None,
            }
        }
        _ => None,
    };
    match program {
        Some(reason) => format!("{error} ({reason})"),
        None => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::fixtures;

    #[test]
    fn program_errors_have_a_reason() {
        let error = |code| TransactionError::InstructionError(4, InstructionError::Custom(code));

        assert!(describe_error(&error(0x177c)).contains("not enough"));
        // Insufficient funds, in the token program
        assert_eq!(describe_error(&error(1)), error(1).to_string());
    }

    #[test]
    fn accounts_of_other_programs_are_rejected() {
        let mut account = fixtures::pool();
        account.owner = Pubkey::new_unique();

        assert_eq!(
            decode_whirlpool(&account).unwrap_err(),
            AccountError::WrongOwner(account.owner)
        );
        assert!(decode_tick_array(&account).is_err());
    }

    #[test]
    fn accounts_of_other_types_are_rejected() {
        assert_eq!(
            decode_whirlpool(&fixtures::position()).unwrap_err(),
            AccountError::WrongType("pool")
        );
        assert_eq!(
            decode_position(&fixtures::pool()).unwrap_err(),
            AccountError::WrongType("position")
        );
        assert!(decode_tick_array(&fixtures::pool()).is_err());
    }

    #[test]
    fn truncated_accounts_are_rejected() {
        let mut account = fixtures::pool();
        account.data.truncate(269);

        assert_eq!(
            decode_whirlpool(&account).unwrap_err(),
            AccountError::Malformed("pool")
        );
    }
}
