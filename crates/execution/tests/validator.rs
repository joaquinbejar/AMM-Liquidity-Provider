//! Every operation, against a local validator with the real SOL/USDC pool.
//!
//! See tests/validator/README.md. Nothing here can reach another network.

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use clmm_lp_execution::prelude::*;
use clmm_lp_protocols::prelude::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::{Keypair, Signature};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use uuid::Uuid;

const URL: &str = "http://127.0.0.1:8899";
const POOL: Pubkey = Pubkey::from_str_const("Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE");
const SOL: u64 = 1_000_000_000;

struct FixedPrices(HashMap<Pubkey, Decimal>);

#[async_trait]
impl PriceSource for FixedPrices {
    async fn usd_prices(&self, _: &[Pubkey]) -> Result<HashMap<Pubkey, Decimal>> {
        Ok(self.0.clone())
    }
}

/// Allows a number of transactions.
struct Allowance(AtomicU32);

#[async_trait]
impl ExecutionGuard for Allowance {
    async fn may_execute(&self) -> bool {
        self.0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
    }
}

struct Setup {
    provider: Arc<RpcProvider>,
    wallet: Arc<Wallet>,
    transactions: Arc<TransactionManager>,
    store: Arc<MemoryOperationStore>,
    sol_price: Decimal,
    usdc: Pubkey,
}

impl Setup {
    async fn new() -> Result<Self> {
        let provider = Arc::new(RpcProvider::localhost());
        let wallet = Arc::new(Wallet::from_keypair(Keypair::new(), "test"));
        let client = RpcClient::new(URL.to_string());
        client
            .request_airdrop(&wallet.pubkey(), 100 * SOL)
            .await
            .context("Is the validator running?")?;
        while provider.get_balance(&wallet.pubkey()).await? == 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let pool = pool(&provider).await?;
        let config = TransactionConfig {
            poll_interval: Duration::from_millis(500),
            ..TransactionConfig::default()
        };
        Ok(Self {
            transactions: Arc::new(TransactionManager::new(provider.clone(), config)),
            provider,
            wallet,
            store: Arc::default(),
            sol_price: pool.price_with_decimals(9, 6),
            usdc: pool.token_mint_b,
        })
    }

    /// An operator like the one of a replica that can send some transactions.
    fn operator(&self, transactions: u32, sol_price: Decimal) -> Operator {
        self.operator_with(self.store.clone(), transactions, sol_price)
    }

    fn operator_with(
        &self,
        store: Arc<dyn OperationStore>,
        transactions: u32,
        sol_price: Decimal,
    ) -> Operator {
        let prices = HashMap::from([(NATIVE_MINT, sol_price), (self.usdc, Decimal::ONE)]);
        Operator::new(
            self.provider.clone(),
            self.transactions.clone(),
            Arc::new(FixedPrices(prices)),
            store,
            Arc::new(Allowance(AtomicU32::new(transactions))),
        )
        .with_wallet(self.wallet.clone())
        .with_limits(OperationLimits {
            max_operation_usd: Decimal::from(1_000),
            ..OperationLimits::default()
        })
    }

    async fn execute(&self, request: OperationRequest) -> Result<Operation> {
        let operator = self.operator(10, self.sol_price);
        let operation = operator
            .submit(Uuid::new_v4(), &request, 50, "test".to_string())
            .await?;
        let operation = operator.run(operation.id).await?;
        assert_eq!(operation.status, OperationStatus::Done, "{operation:?}");
        println!(
            "{}: {} A, {} B, {} lamports, {} transactions",
            request.kind(),
            operation.amount_a,
            operation.amount_b,
            operation.fee_lamports,
            operation.signatures.len()
        );
        Ok(operation)
    }

    async fn snapshot(&self, position: &Pubkey) -> Result<PositionSnapshot> {
        PositionReader::new(self.provider.clone())
            .get_snapshot(position)
            .await
    }

    async fn exists(&self, position: &Pubkey) -> bool {
        self.provider.get_account(position).await.is_ok()
    }
}

async fn pool(provider: &Arc<RpcProvider>) -> Result<WhirlpoolState> {
    WhirlpoolReader::new(provider.clone())
        .get_pool_state(&POOL.to_string())
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the local validator of tests/validator"]
async fn operations_work_on_chain() -> Result<()> {
    let setup = Setup::new().await?;
    let owner = setup.wallet.pubkey();

    // The wallet starts with SOL only
    let actions = WhirlpoolActions::new(setup.provider.clone());
    let swap = actions
        .swap(&owner, &POOL, &NATIVE_MINT, 5 * SOL, 50)
        .await?;
    let prepared = setup
        .transactions
        .prepare(&setup.wallet, &swap.action)
        .await?;
    let effects = setup.transactions.send(&prepared).await?;
    assert_eq!(
        effects.received(&owner, &POOL, &NATIVE_MINT),
        -i128::from(5 * SOL)
    );
    assert_eq!(
        effects.received(&owner, &POOL, &setup.usdc),
        i128::from(swap.estimated_out)
    );

    // Limits
    let state = pool(&setup.provider).await?;
    let (tick_lower, tick_upper) =
        calculate_tick_range(state.tick_current, Decimal::new(10, 2), state.tick_spacing);
    let usdc = (Decimal::from(1_000_000) * setup.sol_price)
        .to_u64()
        .context("price")?;
    let open = |sol: u64| OperationRequest::Open {
        pool: POOL,
        tick_lower,
        tick_upper,
        max_a: sol * SOL,
        max_b: sol * usdc,
    };
    let operator = setup.operator(10, setup.sol_price);
    let too_big = operator.check(&owner, &open(50), 50).await.unwrap_err();
    assert!(too_big.to_string().contains("limit"), "{too_big}");
    let slippage = operator.check(&owner, &open(1), 101).await.unwrap_err();
    assert!(slippage.to_string().contains("slippage"), "{slippage}");
    let manipulated = setup.operator(10, setup.sol_price * Decimal::new(105, 2));
    let price = manipulated.check(&owner, &open(1), 50).await.unwrap_err();
    assert!(
        price.to_string().contains("away from the market"),
        "{price}"
    );

    // Open, increase, decrease and collect
    let opened = setup.execute(open(1)).await?;
    let position = opened.new_position.context("no position")?;
    let first = setup.snapshot(&position).await?;
    assert_eq!(first.position.tick_lower, tick_lower);
    assert!(opened.amount_a < 0 && opened.amount_b < 0);
    assert!(first.amount_a.abs_diff(opened.amount_a.unsigned_abs()) <= 1);

    setup
        .execute(OperationRequest::Increase {
            position,
            max_a: SOL,
            max_b: usdc,
        })
        .await?;
    let increased = setup.snapshot(&position).await?;
    assert!(increased.position.liquidity > first.position.liquidity * 19 / 10);

    let decreased = setup
        .execute(OperationRequest::Decrease {
            position,
            liquidity: increased.position.liquidity / 2,
        })
        .await?;
    assert!(decreased.amount_a > 0 && decreased.amount_b > 0);

    // Someone trades, so there are fees
    let swap = actions
        .swap(&owner, &POOL, &NATIVE_MINT, 2 * SOL, 50)
        .await?;
    let prepared = setup
        .transactions
        .prepare(&setup.wallet, &swap.action)
        .await?;
    setup.transactions.send(&prepared).await?;
    assert!(setup.snapshot(&position).await?.fees_a > 0);
    let collected = setup
        .execute(OperationRequest::Collect { position })
        .await?;
    assert!(collected.amount_a > 0);
    assert_eq!(setup.snapshot(&position).await?.fees_a, 0);

    // The first replica closes the position, and loses the lead before the swap. The
    // new range is not centered, so it needs other amounts
    let spacing = i32::from(state.tick_spacing);
    let rebalance = OperationRequest::Rebalance {
        position,
        tick_lower: tick_lower - 75 * spacing,
        tick_upper: tick_upper - 75 * spacing,
        follow_price: false,
    };
    let replica = setup.operator(1, setup.sol_price);
    let operation = replica
        .submit(Uuid::new_v4(), &rebalance, 50, "test".to_string())
        .await?;
    let duplicate = OperationRequest::Close { position };
    assert!(
        replica
            .submit(Uuid::new_v4(), &duplicate, 50, String::new())
            .await
            .is_err()
    );
    // A client that repeats the request gets the same operation
    let repeated = replica.submit(operation.id, &rebalance, 50, String::new());
    assert_eq!(repeated.await?, operation);
    let stopped = replica.run(operation.id).await?;
    assert_eq!(
        (stopped.status, stopped.step),
        (OperationStatus::Running, Step::Swap)
    );
    assert!(!setup.exists(&position).await);
    let held = stopped.held();
    assert!(held.0 > 0 && held.1 > 0);

    // Not with another wallet: it does not have the tokens
    let other = Wallet::from_keypair(Keypair::new(), "other");
    let stranger = setup
        .operator(10, setup.sol_price)
        .with_wallet(Arc::new(other));
    let error = stranger.run(operation.id).await.unwrap_err().to_string();
    assert!(error.contains("started by the wallet"), "{error}");
    assert_eq!(setup.store.get(operation.id).await?, Some(stopped.clone()));

    // Another replica continues, without closing again
    let done = setup
        .operator(10, setup.sol_price)
        .run(operation.id)
        .await?;
    assert_eq!(done.status, OperationStatus::Done, "{done:?}");
    assert_eq!(done.signatures[0], stopped.signatures[0]);
    let moved = done.new_position.context("no new position")?;
    let after = setup.snapshot(&moved).await?;
    assert!(
        after
            .pool
            .is_tick_in_range(after.position.tick_lower, after.position.tick_upper)
    );
    // Less than 2% of each token is left out
    assert!(
        done.held().0 < held.0 / 50 && done.held().1 < held.1 / 50,
        "{done:?}"
    );
    assert!(setup.store.rebalanced_at(&moved).await?.is_some());

    // A process died after saving a transaction that was never included
    let close = OperationRequest::Close { position: moved };
    let operator = setup.operator(10, setup.sol_price);
    let mut operation = operator
        .submit(Uuid::new_v4(), &close, 50, "test".to_string())
        .await?;
    operation.pending = Some(PendingTransaction {
        signature: Signature::from([9; 64]),
        last_valid_block_height: 0,
    });
    operation.version += 1;
    assert!(setup.store.save(&operation).await?);
    let mut operation = operator.run(operation.id).await?;
    assert_eq!(operation.attempts, 1);
    assert!(operation.pending.is_none() && setup.exists(&moved).await);

    // And another one, after sending a transaction that was included
    let action = actions.close(&owner, &after.position.mint, 50).await?;
    let prepared = setup.transactions.prepare(&setup.wallet, &action).await?;
    setup.transactions.send(&prepared).await?;
    operation.pending = Some(prepared.pending.clone());
    operation.version += 1;
    assert!(setup.store.save(&operation).await?);
    let closed = setup.operator(0, setup.sol_price).run(operation.id).await?;
    assert_eq!(closed.status, OperationStatus::Done);
    assert_eq!(closed.signatures, [prepared.pending.signature.to_string()]);
    assert!(closed.amount_a > 0 && closed.amount_b > 0);
    assert!(!setup.exists(&moved).await);

    // Emptying a position first is another way to close it
    let opened = setup.execute(open(1)).await?;
    let position = opened.new_position.context("no position")?;
    let liquidity = setup.snapshot(&position).await?.position.liquidity;
    setup
        .execute(OperationRequest::Decrease {
            position,
            liquidity,
        })
        .await?;
    let closed = setup.execute(OperationRequest::Close { position }).await?;
    assert_eq!(closed.amount_b, 0);
    assert!(!setup.exists(&position).await);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the local validator of tests/validator"]
async fn a_rebalance_can_be_cancelled_and_retried() -> Result<()> {
    let setup = Setup::new().await?;
    let owner = setup.wallet.pubkey();
    let actions = WhirlpoolActions::new(setup.provider.clone());
    let swap = actions
        .swap(&owner, &POOL, &NATIVE_MINT, 5 * SOL, 50)
        .await?;
    let prepared = setup
        .transactions
        .prepare(&setup.wallet, &swap.action)
        .await?;
    setup.transactions.send(&prepared).await?;

    let state = pool(&setup.provider).await?;
    let spacing = i32::from(state.tick_spacing);
    let (tick_lower, tick_upper) =
        calculate_tick_range(state.tick_current, Decimal::new(10, 2), state.tick_spacing);
    let usdc = (Decimal::from(1_000_000) * setup.sol_price)
        .to_u64()
        .context("price")?;
    let open = |sol: u64| OperationRequest::Open {
        pool: POOL,
        tick_lower,
        tick_upper,
        max_a: sol * SOL,
        max_b: sol * usdc,
    };
    let operator = setup.operator(20, setup.sol_price);

    // An order to close wins over a rebalance that has just closed the position
    let opened = setup.execute(open(1)).await?;
    let position = opened.new_position.context("no position")?;
    let rebalance = OperationRequest::Rebalance {
        position,
        tick_lower: tick_lower - 75 * spacing,
        tick_upper: tick_upper - 75 * spacing,
        follow_price: false,
    };
    let replica = setup.operator(1, setup.sol_price);
    let id = Uuid::new_v4();
    replica.submit(id, &rebalance, 50, String::new()).await?;
    assert_eq!(replica.run(id).await?.step, Step::Swap);
    operator.close_instead(id, 100).await?;
    let cancelled = operator.run(id).await?;
    assert_eq!(cancelled.status, OperationStatus::Done);
    assert_eq!(cancelled.request.kind(), "close");
    assert_eq!(
        (cancelled.signatures.len(), cancelled.new_position),
        (1, None)
    );
    assert!(cancelled.held().0 > 0 && !setup.exists(&position).await);

    // The same, but it arrives while the first transaction is being prepared
    let opened = setup.execute(open(1)).await?;
    let position = opened.new_position.context("no position")?;
    let rebalance = OperationRequest::Rebalance {
        position,
        tick_lower: tick_lower - 75 * spacing,
        tick_upper: tick_upper - 75 * spacing,
        follow_price: false,
    };
    let store = Arc::new(Interrupted(setup.store.clone(), AtomicBool::new(false)));
    let interrupted = setup.operator_with(store, 10, setup.sol_price);
    let id = Uuid::new_v4();
    interrupted
        .submit(id, &rebalance, 50, String::new())
        .await?;
    let closed = interrupted.run(id).await?;
    assert_eq!(closed.status, OperationStatus::Done, "{closed:?}");
    assert_eq!(
        (closed.request.kind(), closed.signatures.len()),
        ("close", 1)
    );
    assert!(!setup.exists(&position).await);

    // Another operation closed the position first
    let mut late = closed.clone();
    late.id = Uuid::new_v4();
    late.status = OperationStatus::Running;
    late.step = Step::Close;
    late.attempts = 2;
    assert!(setup.store.create(&late).await?);
    let waiting = operator.run(late.id).await?;
    assert_eq!(waiting.status, OperationStatus::Running, "{waiting:?}");
    let late = operator.run(late.id).await?;
    assert_eq!(late.status, OperationStatus::Done, "{late:?}");
    assert_eq!(late.signatures.len(), 1);

    // A rebalance that failed with its tokens in the wallet can continue
    let opened = setup.execute(open(1)).await?;
    let position = opened.new_position.context("no position")?;
    let rebalance = OperationRequest::Rebalance {
        position,
        tick_lower: tick_lower - 75 * spacing,
        tick_upper: tick_upper - 75 * spacing,
        follow_price: false,
    };
    let replica = setup.operator(1, setup.sol_price);
    let id = Uuid::new_v4();
    replica.submit(id, &rebalance, 50, String::new()).await?;
    let mut failed = replica.run(id).await?;
    failed.status = OperationStatus::Failed;
    failed.version += 1;
    assert!(setup.store.save(&failed).await?);
    operator.retry(id).await?;
    let done = operator.run(id).await?;
    assert_eq!(done.status, OperationStatus::Done, "{done:?}");
    assert!(operator.retry(id).await.is_err());
    // The fees of the transactions, and the ones of the swap
    let fees = Decimal::new(done.fee_lamports.try_into()?, 9) * setup.sol_price;
    assert!(
        done.cost_usd > fees && done.cost_usd < Decimal::ONE,
        "{done:?}"
    );
    let position = done.new_position.context("no new position")?;
    setup.execute(OperationRequest::Close { position }).await?;
    Ok(())
}

/// Somebody orders to close when the transaction is ready, just before it is saved.
struct Interrupted(Arc<MemoryOperationStore>, AtomicBool);

#[async_trait]
impl OperationStore for Interrupted {
    async fn create(&self, operation: &Operation) -> Result<bool> {
        self.0.create(operation).await
    }
    async fn save(&self, operation: &Operation) -> Result<bool> {
        if operation.pending.is_some() && !self.1.swap(true, Ordering::SeqCst) {
            let mut saved = self.0.get(operation.id).await?.context("no operation")?;
            saved.closing = true;
            saved.version += 1;
            assert!(self.0.save(&saved).await?);
        }
        self.0.save(operation).await
    }
    async fn get(&self, id: Uuid) -> Result<Option<Operation>> {
        self.0.get(id).await
    }
    async fn recent(&self, limit: u32) -> Result<Vec<Operation>> {
        self.0.recent(limit).await
    }
    async fn running(&self) -> Result<Vec<Operation>> {
        self.0.running().await
    }
    async fn rebalanced_at(&self, position: &Pubkey) -> Result<Option<DateTime<Utc>>> {
        self.0.rebalanced_at(position).await
    }
    async fn totals(&self, pool: &Pubkey) -> Result<PoolTotals> {
        self.0.totals(pool).await
    }
}

/// Prices that can fall.
struct FallingPrices(HashMap<Pubkey, Decimal>, AtomicBool);

#[async_trait]
impl PriceSource for FallingPrices {
    async fn usd_prices(&self, _: &[Pubkey]) -> Result<HashMap<Pubkey, Decimal>> {
        let fell = self.1.load(Ordering::Relaxed);
        let factor = Decimal::new(if fell { 9 } else { 10 }, 1);
        let prices = self.0.iter();
        Ok(prices
            .map(|(mint, price)| (*mint, price * factor))
            .collect())
    }
}

#[derive(Default)]
struct Journal {
    start: MemoryJournal,
    halted: AtomicBool,
    decisions: Mutex<Vec<DecisionRecord>>,
}

#[async_trait]
impl StrategyJournal for Journal {
    async fn record(&self, decision: &DecisionRecord) -> Result<()> {
        self.decisions.lock().await.push(decision.clone());
        Ok(())
    }
    async fn starting_pnl(&self, current: Decimal) -> Result<Decimal> {
        self.start.starting_pnl(current).await
    }
    async fn halt(&self) -> Result<()> {
        self.halted.store(true, Ordering::Relaxed);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the local validator of tests/validator"]
async fn the_maximum_loss_closes_and_stops() -> Result<()> {
    let setup = Setup::new().await?;
    let owner = setup.wallet.pubkey();
    let state = pool(&setup.provider).await?;
    // Above the price, so it only needs SOL
    let spacing = i32::from(state.tick_spacing);
    let tick_lower = (state.tick_current.div_euclid(spacing) + 10) * spacing;
    let opened = setup
        .execute(OperationRequest::Open {
            pool: POOL,
            tick_lower,
            tick_upper: tick_lower + 100 * spacing,
            max_a: SOL,
            max_b: 1,
        })
        .await?;
    let position = opened.new_position.context("no position")?;

    let prices = HashMap::from([(NATIVE_MINT, setup.sol_price), (setup.usdc, Decimal::ONE)]);
    let prices = Arc::new(FallingPrices(prices, AtomicBool::new(false)));
    let config = MonitorConfig {
        poll_interval_secs: 1,
        ..MonitorConfig::default()
    };
    let monitor = PositionMonitor::new(setup.provider.clone(), config)
        .with_wallets(vec![owner])
        .with_prices(prices.clone());
    let monitor = Arc::new(monitor);
    let mut executor = StrategyExecutor::new(
        setup.provider.clone(),
        monitor.clone(),
        Arc::new(setup.operator(10, setup.sol_price)),
        ExecutorConfig {
            eval_interval_secs: 1,
            auto_execute: true,
            dry_run: false,
            max_loss_usd: Some(Decimal::ONE),
            ..ExecutorConfig::default()
        },
    );
    let journal = Arc::new(Journal::default());
    executor.set_pool(POOL);
    executor.set_journal(journal.clone());
    executor.set_decision_config(DecisionConfig {
        rule: RebalanceRule::Never,
        ..DecisionConfig::default()
    });

    let follower = monitor.clone();
    let following = tokio::spawn(async move { follower.run(&CircuitBreaker::default()).await });
    let running = tokio::spawn(async move { executor.start().await });
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(setup.exists(&position).await && !running.is_finished());

    prices.1.store(true, Ordering::Relaxed);
    tokio::time::timeout(Duration::from_secs(60), running).await??;
    following.abort();

    assert!(journal.halted.load(Ordering::Relaxed));
    assert!(!setup.exists(&position).await);
    let decisions = journal.decisions.lock().await;
    let last = decisions.last().context("no decisions")?;
    assert_eq!(
        (last.action.as_str(), last.outcome),
        ("close", Outcome::Done)
    );
    assert!(last.reason.contains("since it started"), "{last:?}");
    // Its loss is kept, and closing did not change it
    let pnl = monitor.pool_positions(&POOL).await?;
    assert!(pnl.open.is_empty());
    let fall = setup.sol_price / Decimal::TEN;
    assert!((pnl.realized[0].net_usd() + fall).abs() < Decimal::new(1, 2));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the local validator of tests/validator"]
async fn changes_are_announced() -> Result<()> {
    let provider = Arc::new(RpcProvider::localhost());
    let listener = AccountListener::new(provider.websocket_url());
    let wallet = Keypair::new();
    let address = solana_sdk::signer::Signer::pubkey(&wallet);
    let (accounts, receiver) = tokio::sync::watch::channel([address].into());
    let (sender, mut updates) = tokio::sync::mpsc::channel(8);
    let task = tokio::spawn(async move { listener.run(receiver, sender).await });

    tokio::time::sleep(Duration::from_secs(2)).await;
    RpcClient::new(URL.to_string())
        .request_airdrop(&address, SOL)
        .await?;

    let update = tokio::time::timeout(Duration::from_secs(30), updates.recv()).await?;
    let update = update.context("the listener ended")?;
    assert_eq!((update.address, update.account.lamports), (address, SOL));
    drop(accounts);
    task.await?;
    Ok(())
}
