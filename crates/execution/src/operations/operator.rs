//! Executes operations, step by step.

use super::{
    Operation, OperationRequest, OperationStatus, OperationStore, Step, plan_swap, raw_price,
};
use crate::error::ExecutionError;
use crate::monitor::PriceSource;
use crate::transaction::{Simulation, TransactionManager};
use crate::wallet::Wallet;
use anyhow::Context;
use async_trait::async_trait;
use chrono::{SubsecRound, TimeDelta, Utc};
use clmm_lp_protocols::prelude::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Mutex;
use tracing::{error, info, warn};
use uuid::Uuid;

/// Attempts of an operation that did not change anything yet.
const FIRST_ATTEMPTS: u32 = 3;

/// Attempts of a step when the previous ones are done: about ten minutes.
const LATER_ATTEMPTS: u32 = 8;

/// Orca has no prices beyond this tick.
const MAX_TICK: i32 = 443_636;

/// Limits of every operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationLimits {
    /// Highest value of an operation that puts tokens in a pool.
    pub max_operation_usd: Decimal,
    /// Highest slippage of a transaction.
    pub max_slippage_bps: u16,
    /// Highest difference between the price of the pool and the market, as a
    /// fraction. A bigger one can be a manipulated pool.
    pub max_price_deviation: Decimal,
    /// SOL that must stay in the wallet, for fees and new accounts.
    pub min_sol_lamports: u64,
}

impl Default for OperationLimits {
    fn default() -> Self {
        Self {
            max_operation_usd: Decimal::ONE_HUNDRED,
            max_slippage_bps: 100,                   // 1%
            max_price_deviation: Decimal::new(2, 2), // 2%
            min_sol_lamports: 50_000_000,            // 0.05 SOL
        }
    }
}

/// Tells if this process can execute. Only one replica must do it.
#[async_trait]
pub trait ExecutionGuard: Send + Sync {
    /// Checks it now, not only what was true some time ago.
    async fn may_execute(&self) -> bool;
}

type ChangeCallback = Box<dyn Fn(&Operation) + Send + Sync>;

/// Result of a step.
enum Progress {
    /// Its transaction is confirmed.
    Confirmed(Signature, TransactionEffects),
    /// It was not needed.
    Skipped,
    /// Another replica is the one that executes now.
    NotLeader,
    /// Someone changed the operation: nothing was sent.
    Changed,
}

/// Executes the operations of a wallet, one at a time.
pub struct Operator {
    provider: Arc<RpcProvider>,
    pools: WhirlpoolReader,
    positions: PositionReader,
    actions: WhirlpoolActions,
    transactions: Arc<TransactionManager>,
    prices: Arc<dyn PriceSource>,
    store: Arc<dyn OperationStore>,
    guard: Arc<dyn ExecutionGuard>,
    wallet: Option<Arc<Wallet>>,
    limits: OperationLimits,
    on_change: Option<ChangeCallback>,
    busy: Mutex<()>,
    stopping: AtomicBool,
}

impl Operator {
    /// Creates an operator. Without a wallet it can only simulate.
    #[must_use]
    pub fn new(
        provider: Arc<RpcProvider>,
        transactions: Arc<TransactionManager>,
        prices: Arc<dyn PriceSource>,
        store: Arc<dyn OperationStore>,
        guard: Arc<dyn ExecutionGuard>,
    ) -> Self {
        Self {
            pools: WhirlpoolReader::new(provider.clone()),
            positions: PositionReader::new(provider.clone()),
            actions: WhirlpoolActions::new(provider.clone()),
            provider,
            transactions,
            prices,
            store,
            guard,
            wallet: None,
            limits: OperationLimits::default(),
            on_change: None,
            busy: Mutex::default(),
            stopping: AtomicBool::new(false),
        }
    }

    /// Sets the wallet that signs.
    #[must_use]
    pub fn with_wallet(mut self, wallet: Arc<Wallet>) -> Self {
        self.wallet = Some(wallet);
        self
    }

    /// Sets the limits.
    #[must_use]
    pub fn with_limits(mut self, limits: OperationLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets a function that is called after each change of an operation.
    #[must_use]
    pub fn with_change_callback(
        mut self,
        callback: impl Fn(&Operation) + Send + Sync + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(callback));
        self
    }

    /// Returns the store.
    #[must_use]
    pub fn store(&self) -> &Arc<dyn OperationStore> {
        &self.store
    }

    /// Returns the limits.
    #[must_use]
    pub fn limits(&self) -> &OperationLimits {
        &self.limits
    }

    /// Returns the source of market prices.
    #[must_use]
    pub fn prices(&self) -> &Arc<dyn PriceSource> {
        &self.prices
    }

    /// Address of the wallet that signs.
    #[must_use]
    pub fn wallet(&self) -> Option<Pubkey> {
        self.wallet.as_ref().map(|wallet| wallet.pubkey())
    }

    /// Checks the limits and simulates the first transaction, without signing.
    ///
    /// # Errors
    /// Returns an error if the operation would not start.
    pub async fn check(
        &self,
        owner: &Pubkey,
        request: &OperationRequest,
        slippage_bps: u16,
    ) -> Result<Simulation, ExecutionError> {
        let operation = self
            .validate(owner, request, slippage_bps, String::new())
            .await?;
        self.simulate_first(owner, operation).await
    }

    /// Saves an operation, after the same checks as [`Self::check`]. Nothing is
    /// sent until [`Self::run`]. If there is already an operation with the same
    /// identifier, it is returned instead.
    ///
    /// # Errors
    /// Returns an error if the operation cannot start.
    pub async fn submit(
        &self,
        id: Uuid,
        request: &OperationRequest,
        slippage_bps: u16,
        reason: String,
    ) -> Result<Operation, ExecutionError> {
        let owner = self.signer()?.pubkey();
        if let Some(existing) = self.store.get(id).await? {
            return Ok(existing);
        }
        let mut operation = self.validate(&owner, request, slippage_bps, reason).await?;
        operation.id = id;
        self.simulate_first(&owner, operation.clone()).await?;

        if !self.store.create(&operation).await? {
            // The client can repeat a request that seemed to fail
            return match self.store.get(operation.id).await? {
                Some(existing) => Ok(existing),
                None => Err(ExecutionError::Busy),
            };
        }
        info!(operation = %operation.id, kind = request.kind(), reason = operation.reason, "Operation created");
        self.notify(&operation);
        Ok(operation)
    }

    /// Continues an operation until it ends, it must wait, or [`Self::stop`].
    ///
    /// # Errors
    /// Returns an error if the state cannot be read or saved. The operation can be
    /// run again: nothing is repeated.
    pub async fn run(&self, id: Uuid) -> anyhow::Result<Operation> {
        let _busy = self.busy.lock().await;
        let mut operation = self
            .store
            .get(id)
            .await?
            .with_context(|| format!("There is no operation {id}"))?;
        if operation.status == OperationStatus::Running
            && let Some(first) = operation.signatures.first()
        {
            self.check_payer(&first.parse()?).await?;
        }

        while operation.status == OperationStatus::Running && !self.stopping.load(Ordering::Relaxed)
        {
            if !self.step(&mut operation).await? {
                break;
            }
        }
        Ok(operation)
    }

    /// Makes a running operation end with its position closed, instead of what it was
    /// doing. If the position is already closed, nothing else is opened.
    ///
    /// Any replica can ask for it: the one that executes sees that the operation
    /// changed, and reads it again. The transaction on its way is not lost.
    ///
    /// # Errors
    /// Returns an error if the operation cannot be read or saved.
    pub async fn close_instead(&self, id: Uuid, slippage_bps: u16) -> anyhow::Result<Operation> {
        self.change(id, |operation| {
            if operation.status != OperationStatus::Running || operation.closing {
                return Ok(false);
            }
            operation.closing = true;
            operation.slippage_bps = slippage_bps.min(self.limits.max_slippage_bps);
            operation.attempts = 0;
            operation.retry_at = None;
            Ok(true)
        })
        .await
        .map_err(Into::into)
    }

    /// Continues a failed rebalance that left its tokens in the wallet.
    ///
    /// # Errors
    /// Returns an error if the operation cannot continue.
    pub async fn retry(&self, id: Uuid) -> Result<Operation, ExecutionError> {
        self.signer()?;
        self.change(id, |operation| {
            if operation.status == OperationStatus::Running {
                return Ok(false);
            }
            if !operation.can_retry() {
                return Err(ExecutionError::NotAllowed(
                    "only a rebalance that failed after closing its position can continue"
                        .to_string(),
                ));
            }
            operation.status = OperationStatus::Running;
            operation.attempts = 0;
            operation.retry_at = None;
            operation.error = None;
            Ok(true)
        })
        .await
    }

    /// Changes a saved operation, also if another process is changing it.
    async fn change(
        &self,
        id: Uuid,
        change: impl Fn(&mut Operation) -> Result<bool, ExecutionError>,
    ) -> Result<Operation, ExecutionError> {
        for _ in 0..10 {
            let found = self.store.get(id).await?;
            let mut operation = found.with_context(|| format!("There is no operation {id}"))?;
            if !change(&mut operation)? {
                return Ok(operation);
            }
            operation.version += 1;
            operation.updated_at = Utc::now().trunc_subsecs(6);
            if self.store.save(&operation).await? {
                self.notify(&operation);
                return Ok(operation);
            }
        }
        Err(ExecutionError::Busy)
    }

    /// Continues every operation that is not finished.
    ///
    /// # Errors
    /// Returns an error if the operations cannot be read.
    pub async fn resume(&self) -> anyhow::Result<()> {
        for operation in self.store.running().await? {
            if operation.retry_at.is_some_and(|time| time > Utc::now()) {
                continue;
            }
            if let Err(e) = self.run(operation.id).await {
                warn!(operation = %operation.id, error = %format!("{e:#}"), "Cannot continue");
            }
        }
        Ok(())
    }

    /// Stops after the current transaction. Another process can continue.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
    }

    /// Does a step. Returns whether there can be another one now.
    async fn step(&self, operation: &mut Operation) -> anyhow::Result<bool> {
        operation.redirect();
        if operation.status != OperationStatus::Running {
            if !self.save(operation).await? {
                return self.reload(operation).await;
            }
            self.notify(operation);
            return Ok(false);
        }
        let result = match operation.pending.clone() {
            Some(pending) => match self.transactions.resolve(&pending).await {
                Ok(effects) => {
                    self.check_payer(&pending.signature).await?;
                    Ok(Progress::Confirmed(pending.signature, effects))
                }
                Err(e) => Err(e),
            },
            None => self.attempt(operation).await,
        };

        let next = match result {
            Ok(Progress::Confirmed(signature, effects)) => {
                let received = self.received(operation, &effects);
                operation.cost_usd += self.cost_usd(operation, &effects, received).await;
                operation.advance(&signature, &effects, received);
                true
            }
            Ok(Progress::Skipped) => {
                operation.next_step();
                true
            }
            // It belongs to the other replica: nothing can be saved here
            Ok(Progress::NotLeader) => return Ok(false),
            Ok(Progress::Changed) => return self.reload(operation).await,
            Err(e @ ExecutionError::Unknown(_)) => {
                operation.error = Some(e.to_string());
                false
            }
            Err(e) => {
                self.record_failure(operation, &e);
                false
            }
        };
        // If a transaction is confirmed, the saved operation has it as pending
        if !self.save(operation).await? {
            return self.reload(operation).await;
        }
        self.notify(operation);
        Ok(next)
    }

    /// Reads again an operation that someone changed, usually to close its position. What
    /// was not saved is lost, so nothing of this copy can overwrite the change.
    async fn reload(&self, operation: &mut Operation) -> anyhow::Result<bool> {
        info!(operation = %operation.id, "The operation changed, reading it again");
        let saved = self.store.get(operation.id).await?;
        *operation = saved.context("The operation does not exist any more")?;
        Ok(true)
    }

    /// Prepares and sends the transaction of the next step.
    async fn attempt(&self, operation: &mut Operation) -> Result<Progress, ExecutionError> {
        let wallet = self.signer()?;
        let Some(action) = Box::pin(self.action(&wallet.pubkey(), operation)).await? else {
            return Ok(Progress::Skipped);
        };
        let prepared = self
            .transactions
            .prepare_again(wallet, &action, operation.attempts)
            .await?;

        if !self.guard.may_execute().await {
            warn!(operation = %operation.id, "This replica does not execute any more");
            return Ok(Progress::NotLeader);
        }
        // Saved before sending: whoever continues can find out if it was included
        operation.pending = Some(prepared.pending.clone());
        if !self.save(operation).await? {
            return Ok(Progress::Changed);
        }

        let effects = self.transactions.send(&prepared).await?;
        Ok(Progress::Confirmed(prepared.pending.signature, effects))
    }

    /// Builds the transaction of the next step, or `None` if it is not needed.
    async fn action(
        &self,
        owner: &Pubkey,
        operation: &mut Operation,
    ) -> Result<Option<Action>, ExecutionError> {
        let slippage = operation.slippage_bps;
        let action = match (operation.step, &operation.request) {
            (Step::Swap, _) => return self.swap(owner, operation).await,
            (Step::Open, request) => {
                let (range, amounts) = match *request {
                    OperationRequest::Open {
                        tick_lower,
                        tick_upper,
                        max_a,
                        max_b,
                        ..
                    } => ((tick_lower, tick_upper), (max_a, max_b)),
                    OperationRequest::Rebalance {
                        tick_lower,
                        tick_upper,
                        ..
                    } => ((tick_lower, tick_upper), operation.held()),
                    _ => return Ok(None),
                };
                let pool = self.pool(&operation.pool).await?;
                self.check_price(&pool).await?;
                let open = self
                    .actions
                    .open(owner, &operation.pool, range, amounts, slippage)
                    .await?;
                operation.new_position = Some(open.position);
                open.action
            }
            (
                Step::Increase,
                OperationRequest::Increase {
                    position,
                    max_a,
                    max_b,
                },
            ) => {
                let pool = self.pool(&operation.pool).await?;
                self.check_price(&pool).await?;
                let mint = self.position(position).await?.mint;
                self.actions
                    .increase(owner, &mint, (*max_a, *max_b), slippage)
                    .await?
            }
            (
                Step::Decrease,
                OperationRequest::Decrease {
                    position,
                    liquidity,
                },
            ) => {
                let mint = self.position(position).await?.mint;
                self.actions
                    .decrease(owner, &mint, *liquidity, slippage)
                    .await?
            }
            (Step::Collect, OperationRequest::Collect { position }) => {
                let mint = self.position(position).await?.mint;
                self.actions.collect(owner, &mint).await?
            }
            (
                Step::Close,
                OperationRequest::Close { position } | OperationRequest::Rebalance { position, .. },
            ) => {
                let mint = match self.position(position).await {
                    Ok(position) => position.mint,
                    // Another operation can have closed it. Not at once: an RPC node that is
                    // behind does not have a position that was just opened
                    Err(e)
                        if operation.closing
                            && operation.attempts >= FIRST_ATTEMPTS
                            && e.is::<AccountNotFound>() =>
                    {
                        return Ok(None);
                    }
                    Err(e) => return Err(e.into()),
                };
                self.actions.close(owner, &mint, slippage).await?
            }
            (Step::Finished, _) => return Ok(None),
            (step, request) => {
                return Err(ExecutionError::NotAllowed(format!(
                    "a {} has no step {step:?}",
                    request.kind()
                )));
            }
        };
        Ok(Some(action))
    }

    /// Builds the swap between closing a position and opening the next one.
    async fn swap(
        &self,
        owner: &Pubkey,
        operation: &mut Operation,
    ) -> Result<Option<Action>, ExecutionError> {
        let pool = self.pool(&operation.pool).await?;
        self.check_price(&pool).await?;

        let held = operation.held();
        let OperationRequest::Rebalance {
            tick_lower,
            tick_upper,
            follow_price,
            ..
        } = &mut operation.request
        else {
            return Ok(None);
        };
        if *follow_price {
            (*tick_lower, *tick_upper) = follow(
                pool.tick_current,
                (*tick_lower, *tick_upper),
                pool.tick_spacing,
            );
        }

        let range = (*tick_lower, *tick_upper);
        Box::pin(self.quote_swap(owner, &pool, held, range, operation.slippage_bps)).await
    }

    /// Builds the swap that some tokens need to fit in a range, or `None` if they
    /// need none. It must not move the price more than the slippage.
    async fn quote_swap(
        &self,
        owner: &Pubkey,
        pool: &WhirlpoolState,
        held: (u64, u64),
        range: (i32, i32),
        slippage_bps: u16,
    ) -> Result<Option<Action>, ExecutionError> {
        let address = pool.address.parse().context("Invalid pool address")?;
        let fee_rate = pool.fee_rate().to_f64().unwrap_or_default();
        let Some(plan) = plan_swap(held, pool.sqrt_price, range, fee_rate) else {
            return Ok(None);
        };
        let mint_in = if plan.sell_a {
            pool.token_mint_a
        } else {
            pool.token_mint_b
        };
        let swap = self
            .actions
            .swap(owner, &address, &mint_in, plan.amount, slippage_bps)
            .await?;

        // The slippage only covers changes after the quote, not the size of the swap
        let price = raw_price(pool.sqrt_price);
        let price = if plan.sell_a { price } else { 1.0 / price };
        let expected = plan.amount as f64 * price * (1.0 - fee_rate);
        let impact = 1.0 - swap.estimated_out as f64 / expected;
        // It is not a number if nothing was expected
        if impact.is_nan() || impact > f64::from(slippage_bps) / 10_000.0 {
            return Err(ExecutionError::Rejected(format!(
                "the swap would move the price {:.2}%",
                impact * 100.0
            )));
        }
        Ok(Some(swap.action))
    }

    /// Checks the limits that can be checked before starting.
    async fn validate(
        &self,
        owner: &Pubkey,
        request: &OperationRequest,
        slippage_bps: u16,
        reason: String,
    ) -> Result<Operation, ExecutionError> {
        if slippage_bps == 0 || slippage_bps > self.limits.max_slippage_bps {
            return Err(ExecutionError::NotAllowed(format!(
                "the slippage must be between 1 and {} basis points",
                self.limits.max_slippage_bps
            )));
        }
        let address = match request {
            OperationRequest::Open { pool, .. } => *pool,
            _ => {
                let position = request
                    .position()
                    .context("The operation has no position")?;
                let on_chain = self.position(&position).await?;
                if let OperationRequest::Decrease { liquidity, .. } = request
                    && !(1..=on_chain.liquidity).contains(liquidity)
                {
                    return Err(ExecutionError::NotAllowed(format!(
                        "the position has a liquidity of {}",
                        on_chain.liquidity
                    )));
                }
                on_chain.pool
            }
        };
        let pool = self.pool(&address).await?;
        check_range(request, pool.tick_spacing)?;

        // Taking tokens out is always allowed
        let deposit = match request {
            OperationRequest::Open { max_a, max_b, .. }
            | OperationRequest::Increase { max_a, max_b, .. } => Some(((*max_a, *max_b), true)),
            OperationRequest::Rebalance {
                position,
                tick_lower,
                tick_upper,
                ..
            } => {
                let snapshot = self.positions.get_snapshot(position).await?;
                let amount_a = snapshot.amount_a.saturating_add(snapshot.fees_a);
                let amount_b = snapshot.amount_b.saturating_add(snapshot.fees_b);
                // Better now than with the position already closed
                let range = (*tick_lower, *tick_upper);
                let swap = self.quote_swap(owner, &pool, (amount_a, amount_b), range, slippage_bps);
                // On the heap: these futures are large, and they are nested
                Box::pin(swap).await?;
                Some(((amount_a, amount_b), false))
            }
            _ => None,
        };
        if let Some(((amount_a, amount_b), from_wallet)) = deposit {
            let value = self.check_price(&pool).await?.value(amount_a, amount_b);
            if value > self.limits.max_operation_usd {
                return Err(ExecutionError::NotAllowed(format!(
                    "the operation is worth {:.2} USD, and the limit is {}",
                    value, self.limits.max_operation_usd
                )));
            }
            if value.is_zero() {
                return Err(ExecutionError::NotAllowed(
                    "there are no tokens".to_string(),
                ));
            }
            let spent = match () {
                () if !from_wallet => 0,
                () if pool.token_mint_a == NATIVE_MINT => amount_a,
                () if pool.token_mint_b == NATIVE_MINT => amount_b,
                () => 0,
            };
            let needed = self.limits.min_sol_lamports.saturating_add(spent);
            let balance = self.provider.get_balance(owner).await?;
            if balance < needed {
                return Err(ExecutionError::NotAllowed(format!(
                    "the wallet has {balance} lamports, and {needed} are needed"
                )));
            }
        }
        let mints = (pool.token_mint_a, pool.token_mint_b);
        Ok(Operation::new(
            request.clone(),
            address,
            mints,
            slippage_bps,
            reason,
        ))
    }

    async fn simulate_first(
        &self,
        owner: &Pubkey,
        mut operation: Operation,
    ) -> Result<Simulation, ExecutionError> {
        let action = Box::pin(self.action(owner, &mut operation))
            .await?
            .context("The operation has nothing to do")?;
        self.transactions.simulate(owner, &action).await
    }

    /// Checks that the price of the pool is the one of the market.
    async fn check_price(&self, pool: &WhirlpoolState) -> Result<Market, ExecutionError> {
        let (mint_a, mint_b) = (pool.token_mint_a, pool.token_mint_b);
        let prices = self.prices.usd_prices(&[mint_a, mint_b]).await?;
        let (Some(price_a), Some(price_b)) = (prices.get(&mint_a), prices.get(&mint_b)) else {
            return Err(ExecutionError::NotAllowed(
                "the tokens have no market price to compare with".to_string(),
            ));
        };
        let (decimals_a, decimals_b) = self.pools.get_decimals(pool).await?;
        let market = Market {
            price_a: *price_a,
            price_b: *price_b,
            decimals_a,
            decimals_b,
        };
        let deviation = market.deviation(pool.price_with_decimals(decimals_a, decimals_b));
        if deviation.is_none_or(|d| d > self.limits.max_price_deviation) {
            return Err(ExecutionError::NotAllowed(format!(
                "the price of the pool is {:.2}% away from the market",
                deviation.unwrap_or(Decimal::ONE) * Decimal::ONE_HUNDRED
            )));
        }
        Ok(market)
    }

    async fn pool(&self, address: &Pubkey) -> anyhow::Result<WhirlpoolState> {
        self.pools.get_pool_state(&address.to_string()).await
    }

    async fn position(&self, address: &Pubkey) -> anyhow::Result<OnChainPosition> {
        self.positions.get_position(&address.to_string()).await
    }

    /// Checks that this wallet is the one that started an operation. With another
    /// one, its tokens would be out of reach, and the ones of this wallet at risk.
    async fn check_payer(&self, signature: &Signature) -> anyhow::Result<()> {
        let wallet = self.signer()?.pubkey();
        let payer = self.provider.get_transaction_payer(signature).await?;
        anyhow::ensure!(
            payer == wallet,
            "it was started by the wallet {payer}, and this one is {wallet}: \
             use the first one again to finish it"
        );
        Ok(())
    }

    fn signer(&self) -> Result<&Wallet, ExecutionError> {
        self.wallet
            .as_deref()
            .ok_or_else(|| ExecutionError::NotAllowed("there is no wallet to sign".to_string()))
    }

    fn received(&self, operation: &Operation, effects: &TransactionEffects) -> (i128, i128) {
        let wallet = self.wallet().unwrap_or_default();
        (
            effects.received(&wallet, &operation.pool, &operation.mint_a),
            effects.received(&wallet, &operation.pool, &operation.mint_b),
        )
    }

    /// USD cost of a transaction: its fee and, in a swap, the value that was lost.
    async fn cost_usd(
        &self,
        operation: &Operation,
        effects: &TransactionEffects,
        (received_a, received_b): (i128, i128),
    ) -> Decimal {
        let (mint_a, mint_b) = (operation.mint_a, operation.mint_b);
        let cost = async {
            let mints = [mint_a, mint_b, NATIVE_MINT];
            let prices = self.prices.usd_prices(&mints).await?;
            let price = |mint: &Pubkey| prices.get(mint).copied().context("Missing price");
            let units = |amount: i128, decimals: u8| {
                Decimal::try_from_i128_with_scale(amount, decimals.into())
                    .context("The amount is too large")
            };
            let mut cost = units(i128::from(effects.fee), 9)? * price(&NATIVE_MINT)?;
            if operation.step == Step::Swap {
                let pool = self.pool(&operation.pool).await?;
                let (decimals_a, decimals_b) = self.pools.get_decimals(&pool).await?;
                cost -= units(received_a, decimals_a)? * price(&mint_a)?;
                cost -= units(received_b, decimals_b)? * price(&mint_b)?;
            }
            anyhow::Ok(cost)
        };
        // The transaction is done: the operation must go on without it
        cost.await.unwrap_or_else(|e| {
            warn!(operation = %operation.id, error = %format!("{e:#}"), "Cannot know the cost");
            Decimal::ZERO
        })
    }

    /// Decides if a failed step is tried again.
    fn record_failure(&self, operation: &mut Operation, error: &ExecutionError) {
        let untouched = operation.signatures.is_empty();
        let hopeless = match error {
            ExecutionError::NotAllowed(_) => true,
            ExecutionError::Other(e) => e.is::<AccountNotFound>() || e.is::<AccountError>(),
            _ => false,
        };
        operation.pending = None;
        operation.attempts += 1;
        let limit = if untouched {
            FIRST_ATTEMPTS
        } else {
            LATER_ATTEMPTS
        };

        let mut message = error.to_string();
        if operation.attempts >= limit || (untouched && hopeless) {
            operation.status = OperationStatus::Failed;
            operation.retry_at = None;
            if operation.step == Step::Open {
                // It was never opened
                operation.new_position = None;
            }
            let (held_a, held_b) = operation.held();
            if !untouched && (held_a, held_b) != (0, 0) {
                message = format!(
                    "{message}. The tokens are in the wallet: {held_a} of {} and {held_b} of {}",
                    operation.mint_a, operation.mint_b
                );
            }
            error!(operation = %operation.id, error = message, "Operation failed");
        } else {
            let seconds = 5 * 2_i64.pow(operation.attempts.min(6));
            operation.retry_at = Some(Utc::now() + TimeDelta::seconds(seconds));
            warn!(operation = %operation.id, error = message, seconds, "Step failed, trying later");
        }
        operation.error = Some(message);
    }

    /// Saves an operation. Returns `false` if someone changed it since it was read. The
    /// version only goes up if it was saved: otherwise the next save would overwrite
    /// that change.
    async fn save(&self, operation: &mut Operation) -> anyhow::Result<bool> {
        let version = operation.version;
        operation.version += 1;
        operation.updated_at = Utc::now();
        let saved = self.store.save(operation).await;
        if !matches!(saved, Ok(true)) {
            operation.version = version;
        }
        saved
    }

    fn notify(&self, operation: &Operation) {
        if let Some(callback) = &self.on_change {
            callback(operation);
        }
    }
}

/// Checks the range of a new position.
fn check_range(request: &OperationRequest, spacing: u16) -> Result<(), ExecutionError> {
    let (OperationRequest::Open {
        tick_lower,
        tick_upper,
        ..
    }
    | OperationRequest::Rebalance {
        tick_lower,
        tick_upper,
        ..
    }) = request
    else {
        return Ok(());
    };
    let spacing = i32::from(spacing.max(1));
    if tick_lower % spacing != 0 || tick_upper % spacing != 0 {
        return Err(ExecutionError::NotAllowed(format!(
            "the ticks must be multiples of {spacing}"
        )));
    }
    if tick_lower >= tick_upper || *tick_lower < -MAX_TICK || *tick_upper > MAX_TICK {
        return Err(ExecutionError::NotAllowed(
            "the lower tick must be below the upper one, and both in the limits of Orca"
                .to_string(),
        ));
    }
    Ok(())
}

/// Prices of the tokens of a pool.
struct Market {
    price_a: Decimal,
    price_b: Decimal,
    decimals_a: u8,
    decimals_b: u8,
}

impl Market {
    /// USD value of some raw amounts.
    fn value(&self, amount_a: u64, amount_b: u64) -> Decimal {
        let units = |amount: u64, decimals: u8| {
            Decimal::try_from_i128_with_scale(i128::from(amount), decimals.into())
                .unwrap_or(Decimal::MAX)
        };
        let value_a = units(amount_a, self.decimals_a).checked_mul(self.price_a);
        let value_b = units(amount_b, self.decimals_b).checked_mul(self.price_b);
        value_a
            .zip(value_b)
            .and_then(|(a, b)| a.checked_add(b))
            .unwrap_or(Decimal::MAX)
    }

    /// Difference between a price of A in B and the market, as a fraction.
    fn deviation(&self, pool_price: Decimal) -> Option<Decimal> {
        let market = self.price_a.checked_div(self.price_b)?;
        let ratio = pool_price.checked_div(market)?;
        Some((ratio - Decimal::ONE).abs())
    }
}

/// Moves a range, with the same width, if the price is not near its center. It never
/// leaves the limits of Orca.
fn follow(tick: i32, (lower, upper): (i32, i32), spacing: u16) -> (i32, i32) {
    let width = upper - lower;
    let center = lower + width / 2;
    if (tick - center).abs() <= width / 4 {
        return (lower, upper);
    }
    let spacing = i32::from(spacing.max(1));
    let shift = (f64::from(tick - center) / f64::from(spacing)).round() as i32 * spacing;
    let highest = MAX_TICK / spacing * spacing;
    // First the upper limit, so a range that does not fit starts at the lower one
    let lower = (lower + shift).min(highest - width).max(-highest);
    (lower, lower + width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::MemoryOperationStore;
    use rust_decimal_macros::dec;
    use std::collections::HashMap;

    #[test]
    fn ranges_follow_the_price_only_when_it_moves_away() {
        assert_eq!(follow(20, (-100, 100), 8), (-100, 100));
        assert_eq!(follow(90, (-100, 100), 8), (-12, 188));
        assert_eq!(follow(-90, (-100, 100), 8), (-188, 12));
        // Near the limits, that are 443632 for this spacing
        assert_eq!(follow(443_600, (0, 800), 8), (442_832, 443_632));
        assert_eq!(follow(-443_600, (0, 800), 8), (-443_632, -442_832));
    }

    struct Nothing;

    #[async_trait]
    impl PriceSource for Nothing {
        async fn usd_prices(&self, _: &[Pubkey]) -> anyhow::Result<HashMap<Pubkey, Decimal>> {
            Ok(HashMap::new())
        }
    }

    #[async_trait]
    impl ExecutionGuard for Nothing {
        async fn may_execute(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn an_order_to_close_is_not_overwritten() {
        let provider = Arc::new(RpcProvider::new(RpcConfig::default()));
        let store = Arc::new(MemoryOperationStore::default());
        let operator = Operator::new(
            provider.clone(),
            Arc::new(TransactionManager::new(provider, Default::default())),
            Arc::new(Nothing),
            store.clone(),
            Arc::new(Nothing),
        );
        let request = OperationRequest::Rebalance {
            position: Pubkey::new_unique(),
            tick_lower: -8,
            tick_upper: 8,
            follow_price: false,
        };
        let pool = Pubkey::new_unique();
        let operation = Operation::new(request, pool, Default::default(), 50, String::new());
        store.create(&operation).await.unwrap();

        // It arrives while the step is being prepared
        let mut running = operation.clone();
        operator.close_instead(operation.id, 100).await.unwrap();

        for _ in 0..2 {
            let mut old = operation.clone();
            assert!(!operator.save(&mut old).await.unwrap());
            assert!(!operator.save(&mut old).await.unwrap());
        }
        // The step fails, because there is no wallet, and reads the order
        assert!(operator.step(&mut running).await.unwrap());
        assert!(running.closing);
        assert_eq!(running.attempts, 0);
        assert!(!operator.step(&mut running).await.unwrap());
        let saved = store.get(operation.id).await.unwrap().unwrap();
        assert!(saved.closing);
        assert_eq!(saved.request.kind(), "close");
    }

    #[test]
    fn wrong_ranges_are_not_allowed() {
        let check = |tick_lower, tick_upper| {
            let request = OperationRequest::Open {
                pool: Pubkey::default(),
                tick_lower,
                tick_upper,
                max_a: 1,
                max_b: 1,
            };
            check_range(&request, 4).is_ok()
        };

        assert!(check(-8, 8));
        for (lower, upper) in [(8, 8), (8, -8), (-7, 8), (-8, 9), (-8, 443_640)] {
            assert!(!check(lower, upper), "{lower} {upper}");
        }
    }

    #[test]
    fn the_market_values_amounts_and_detects_other_prices() {
        let market = Market {
            price_a: dec!(60),
            price_b: dec!(1),
            decimals_a: 9,
            decimals_b: 6,
        };

        assert_eq!(market.value(500_000_000, 2_000_000), dec!(32));
        assert_eq!(market.deviation(dec!(63)), Some(dec!(0.05)));
        assert_eq!(market.deviation(dec!(57)), Some(dec!(0.05)));
    }
}
