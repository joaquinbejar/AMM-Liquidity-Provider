//! Operations and their state.

use super::{as_string, optional_key};
use crate::transaction::PendingTransaction;
use chrono::{DateTime, SubsecRound, Utc};
use clmm_lp_protocols::prelude::TransactionEffects;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;
use uuid::Uuid;

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OperationRequest {
    /// Open a position.
    Open {
        /// Pool.
        #[serde(with = "as_string")]
        pool: Pubkey,
        /// Lower tick.
        tick_lower: i32,
        /// Upper tick.
        tick_upper: i32,
        /// Maximum amount of token A.
        max_a: u64,
        /// Maximum amount of token B.
        max_b: u64,
    },
    /// Add liquidity.
    Increase {
        /// Position.
        #[serde(with = "as_string")]
        position: Pubkey,
        /// Maximum amount of token A.
        max_a: u64,
        /// Maximum amount of token B.
        max_b: u64,
    },
    /// Remove part of the liquidity.
    Decrease {
        /// Position.
        #[serde(with = "as_string")]
        position: Pubkey,
        /// Liquidity to remove.
        #[serde(with = "as_string")]
        liquidity: u128,
    },
    /// Collect fees and rewards.
    Collect {
        /// Position.
        #[serde(with = "as_string")]
        position: Pubkey,
    },
    /// Remove everything and close the position.
    Close {
        /// Position.
        #[serde(with = "as_string")]
        position: Pubkey,
    },
    /// Close a position and open another one with its tokens.
    Rebalance {
        /// Position.
        #[serde(with = "as_string")]
        position: Pubkey,
        /// Lower tick of the new one.
        tick_lower: i32,
        /// Upper tick of the new one.
        tick_upper: i32,
        /// Whether to move the new range if the price leaves its center before it
        /// is open.
        follow_price: bool,
    },
}

impl OperationRequest {
    /// Position that is changed. A new one has no address yet.
    #[must_use]
    pub fn position(&self) -> Option<Pubkey> {
        match self {
            Self::Open { .. } => None,
            Self::Increase { position, .. }
            | Self::Decrease { position, .. }
            | Self::Collect { position }
            | Self::Close { position }
            | Self::Rebalance { position, .. } => Some(*position),
        }
    }

    /// Name of the kind of operation.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Open { .. } => "open",
            Self::Increase { .. } => "increase",
            Self::Decrease { .. } => "decrease",
            Self::Collect { .. } => "collect",
            Self::Close { .. } => "close",
            Self::Rebalance { .. } => "rebalance",
        }
    }

    pub(super) fn first_step(&self) -> Step {
        match self {
            Self::Open { .. } => Step::Open,
            Self::Increase { .. } => Step::Increase,
            Self::Decrease { .. } => Step::Decrease,
            Self::Collect { .. } => Step::Collect,
            Self::Close { .. } | Self::Rebalance { .. } => Step::Close,
        }
    }
}

/// Transaction that an operation needs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Open the position.
    Open,
    /// Add liquidity.
    Increase,
    /// Remove liquidity.
    Decrease,
    /// Collect fees.
    Collect,
    /// Close the position.
    Close,
    /// Swap the tokens to the ratio of the new range.
    Swap,
    /// Nothing else.
    Finished,
}

/// Status of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    /// It is not finished.
    Running,
    /// It finished.
    Done,
    /// It was given up. The error says where the funds are.
    Failed,
}

impl OperationStatus {
    /// Name of the status.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

/// An operation and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    /// Identifier.
    pub id: Uuid,
    /// What to do.
    pub request: OperationRequest,
    /// Who asked for it, and why.
    pub reason: String,
    /// Maximum slippage of each transaction.
    pub slippage_bps: u16,
    /// Pool.
    #[serde(with = "as_string")]
    pub pool: Pubkey,
    /// Mint of token A.
    #[serde(with = "as_string")]
    pub mint_a: Pubkey,
    /// Mint of token B.
    #[serde(with = "as_string")]
    pub mint_b: Pubkey,
    /// Whether it must end with the position closed, whatever it was doing.
    #[serde(default)]
    pub closing: bool,
    /// Status.
    pub status: OperationStatus,
    /// Next transaction.
    pub step: Step,
    /// Transaction of this step that was maybe sent.
    pub pending: Option<PendingTransaction>,
    /// Address of the new position. It exists once the operation is done.
    #[serde(with = "optional_key")]
    pub new_position: Option<Pubkey>,
    /// Token A that left the pool for the wallet, or the other way if negative.
    pub amount_a: i64,
    /// Token B that left the pool for the wallet, or the other way if negative.
    pub amount_b: i64,
    /// Fees paid, in lamports.
    pub fee_lamports: u64,
    /// Fees paid and value lost in the swaps, in USD at that moment.
    #[serde(default)]
    pub cost_usd: Decimal,
    /// Signatures of the confirmed transactions.
    pub signatures: Vec<String>,
    /// Failed attempts of this step.
    pub attempts: u32,
    /// Time of the next attempt.
    pub retry_at: Option<DateTime<Utc>>,
    /// Last error.
    pub error: Option<String>,
    /// Number of changes. Two replicas cannot save the same one.
    pub version: i64,
    /// Creation time.
    pub created_at: DateTime<Utc>,
    /// Time of the last change.
    pub updated_at: DateTime<Utc>,
}

impl Operation {
    /// Creates an operation, not started.
    #[must_use]
    pub fn new(
        request: OperationRequest,
        pool: Pubkey,
        (mint_a, mint_b): (Pubkey, Pubkey),
        slippage_bps: u16,
        reason: String,
    ) -> Self {
        // The precision of PostgreSQL
        let now = Utc::now().trunc_subsecs(6);
        Self {
            id: Uuid::new_v4(),
            step: request.first_step(),
            request,
            reason,
            slippage_bps,
            pool,
            mint_a,
            mint_b,
            closing: false,
            status: OperationStatus::Running,
            pending: None,
            new_position: None,
            amount_a: 0,
            amount_b: 0,
            fee_lamports: 0,
            cost_usd: Decimal::ZERO,
            signatures: Vec::new(),
            attempts: 0,
            retry_at: None,
            error: None,
            version: 0,
            created_at: now,
            updated_at: now,
        }
    }

    /// Tokens in the wallet that belong to this operation.
    #[must_use]
    pub fn held(&self) -> (u64, u64) {
        let positive = |amount: i64| u64::try_from(amount).unwrap_or_default();
        (positive(self.amount_a), positive(self.amount_b))
    }

    /// Applies the result of the transaction of this step.
    pub(super) fn advance(
        &mut self,
        signature: &Signature,
        effects: &TransactionEffects,
        (received_a, received_b): (i128, i128),
    ) {
        let add = |amount: i64, received: i128| {
            i64::try_from(i128::from(amount) + received).unwrap_or(if received > 0 {
                i64::MAX
            } else {
                i64::MIN
            })
        };
        self.amount_a = add(self.amount_a, received_a);
        self.amount_b = add(self.amount_b, received_b);
        self.fee_lamports += effects.fee;
        self.signatures.push(signature.to_string());
        self.next_step();
    }

    /// Changes an operation that must end with the position closed, if it has no
    /// transaction on its way.
    pub(super) fn redirect(&mut self) {
        if !self.closing || self.pending.is_some() || self.step == Step::Finished {
            return;
        }
        match (&self.request, self.step) {
            // It is already closed: the tokens stay in the wallet
            (OperationRequest::Rebalance { position, .. }, Step::Swap | Step::Open) => {
                self.close(*position);
                self.step = Step::Finished;
                self.status = OperationStatus::Done;
                self.error = None;
            }
            (request, _) => match request.position() {
                Some(position) => self.close(position),
                None => {
                    self.status = OperationStatus::Failed;
                    self.new_position = None;
                    self.error = Some("cancelled before opening the position".to_string());
                }
            },
        }
    }

    fn close(&mut self, position: Pubkey) {
        self.request = OperationRequest::Close { position };
        self.new_position = None;
        self.step = Step::Close;
    }

    /// Whether a failed operation can continue: it closed a position, and its tokens
    /// are waiting in the wallet.
    #[must_use]
    pub fn can_retry(&self) -> bool {
        self.status == OperationStatus::Failed
            && matches!(self.request, OperationRequest::Rebalance { .. })
            && matches!(self.step, Step::Swap | Step::Open)
            && self.held() != (0, 0)
    }

    /// Goes to the next step.
    pub(super) fn next_step(&mut self) {
        self.pending = None;
        self.attempts = 0;
        self.retry_at = None;
        self.error = None;
        if self.closing && self.step != Step::Close {
            let opened = self.new_position.filter(|_| self.step == Step::Open);
            if let Some(position) = opened.or(self.request.position())
                && self.step != Step::Swap
            {
                self.close(position);
                return;
            }
        }
        let rebalance = matches!(self.request, OperationRequest::Rebalance { .. });
        self.step = match self.step {
            Step::Close if rebalance => Step::Swap,
            Step::Swap => Step::Open,
            _ => Step::Finished,
        };
        if self.step == Step::Finished {
            self.status = OperationStatus::Done;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rebalance() -> Operation {
        let request = OperationRequest::Rebalance {
            position: Pubkey::new_unique(),
            tick_lower: -8,
            tick_upper: 8,
            follow_price: true,
        };
        Operation::new(
            request,
            Pubkey::new_unique(),
            Default::default(),
            50,
            String::new(),
        )
    }

    #[test]
    fn a_rebalance_closes_swaps_and_opens_with_its_own_tokens() {
        let mut operation = rebalance();
        let (signature, effects) = (
            Signature::default(),
            TransactionEffects {
                fee: 10,
                ..TransactionEffects::default()
            },
        );
        assert_eq!(operation.step, Step::Close);

        operation.advance(&signature, &effects, (1_000, 0));
        assert_eq!((operation.step, operation.held()), (Step::Swap, (1_000, 0)));

        operation.advance(&signature, &effects, (-400, 90));
        assert_eq!((operation.step, operation.held()), (Step::Open, (600, 90)));

        operation.advance(&signature, &effects, (-600, -88));
        assert_eq!(operation.status, OperationStatus::Done);
        assert_eq!(operation.held(), (0, 2));
        assert_eq!(operation.fee_lamports, 30);
    }

    /// Confirms the transaction of the current step.
    fn confirm(operation: &mut Operation, received: (i128, i128)) {
        let effects = TransactionEffects::default();
        operation.advance(&Signature::default(), &effects, received);
    }

    fn pending() -> Option<PendingTransaction> {
        Some(PendingTransaction {
            signature: Signature::from([7; 64]),
            last_valid_block_height: 9,
        })
    }

    #[test]
    fn a_rebalance_that_must_close_opens_nothing_else() {
        // Before closing: it only closes
        let mut early = rebalance();
        early.closing = true;
        early.redirect();
        assert_eq!(early.request.kind(), "close");
        confirm(&mut early, (5, 5));
        assert_eq!(early.status, OperationStatus::Done);

        // With the position closed: the tokens stay in the wallet
        let mut closed = rebalance();
        confirm(&mut closed, (5, 5));
        closed.closing = true;
        closed.redirect();
        assert_eq!(closed.status, OperationStatus::Done);
        assert_eq!(closed.held(), (5, 5));

        // The new one was already on its way: it is closed too
        let mut late = rebalance();
        confirm(&mut late, (5, 5));
        confirm(&mut late, (0, 0));
        let new = Pubkey::new_unique();
        (late.new_position, late.pending) = (Some(new), pending());
        late.closing = true;
        late.redirect();
        assert_eq!(late.step, Step::Open, "the transaction can be included");
        confirm(&mut late, (-5, -5));
        assert_eq!(late.request, OperationRequest::Close { position: new });
        assert_eq!(
            (late.status, late.step),
            (OperationStatus::Running, Step::Close)
        );
        confirm(&mut late, (5, 5));
        assert_eq!(late.status, OperationStatus::Done);
    }

    #[test]
    fn an_opening_that_must_close_is_cancelled() {
        let request = OperationRequest::Open {
            pool: Pubkey::new_unique(),
            tick_lower: -8,
            tick_upper: 8,
            max_a: 1,
            max_b: 1,
        };
        let mints = Default::default();
        let mut open = Operation::new(request, Pubkey::new_unique(), mints, 50, String::new());
        open.closing = true;
        open.redirect();
        assert_eq!(open.status, OperationStatus::Failed);
    }

    #[test]
    fn only_a_rebalance_with_tokens_in_the_wallet_can_be_retried() {
        let mut operation = rebalance();
        operation.status = OperationStatus::Failed;
        assert!(!operation.can_retry(), "the position is still open");
        operation.status = OperationStatus::Running;
        confirm(&mut operation, (5, 5));
        assert!(!operation.can_retry(), "it did not fail");
        operation.status = OperationStatus::Failed;
        assert!(operation.can_retry());
    }

    #[test]
    fn operations_survive_json() {
        let mut operation = rebalance();
        operation.new_position = Some(Pubkey::new_unique());
        operation.pending = Some(PendingTransaction {
            signature: Signature::from([7; 64]),
            last_valid_block_height: 9,
        });

        let json = serde_json::to_value(&operation).unwrap();

        assert_eq!(json["request"]["kind"], "rebalance");
        assert_eq!(
            serde_json::from_value::<Operation>(json).unwrap(),
            operation
        );

        let request = OperationRequest::Decrease {
            position: Pubkey::new_unique(),
            liquidity: u128::MAX,
        };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(
            serde_json::from_str::<OperationRequest>(&json).unwrap(),
            request
        );
    }
}
