//! RPC provider with automatic failover and retry logic.

use super::{CommitmentLevel, HealthChecker, RpcConfig};
use anyhow::{Context, Result};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::{
    CommitmentConfig, RpcSendTransactionConfig, RpcSimulateTransactionConfig,
};
use solana_client::rpc_request::{RpcRequest, TokenAccountsFilter};
use solana_client::rpc_response::RpcSimulateTransactionResult;
use solana_sdk::account::Account;
use solana_sdk::hash::Hash;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;
use solana_sdk::transaction::{Transaction, TransactionError};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tokio::time::sleep;
use tracing::{debug, info, warn};

/// The account does not exist. It is an answer, not a failure of the endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("account not found: {0}")]
pub struct AccountNotFound(pub Pubkey);

/// Balance of a token account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBalance {
    /// Token mint.
    pub mint: Pubkey,
    /// Raw amount.
    pub amount: u64,
    /// Decimals of the mint.
    pub decimals: u8,
}

impl TokenBalance {
    /// Reads the `jsonParsed` encoding of a token account.
    fn from_parsed(data: &serde_json::Value) -> Option<Self> {
        let info = data.pointer("/parsed/info")?;
        let token_amount = info.get("tokenAmount")?;
        Some(Self {
            mint: info.get("mint")?.as_str()?.parse().ok()?,
            amount: token_amount.get("amount")?.as_str()?.parse().ok()?,
            decimals: token_amount.get("decimals")?.as_u64()?.try_into().ok()?,
        })
    }
}

/// RPC provider with automatic failover and health checking.
pub struct RpcProvider {
    /// Configuration.
    config: RpcConfig,
    /// Health checker.
    health: Arc<HealthChecker>,
    /// Current active endpoint index.
    current_endpoint_idx: Arc<RwLock<usize>>,
}

impl RpcProvider {
    /// Creates a new RPC provider with the given configuration.
    #[must_use]
    pub fn new(config: RpcConfig) -> Self {
        Self {
            config,
            health: Arc::new(HealthChecker::new()),
            current_endpoint_idx: Arc::new(RwLock::new(0)),
        }
    }

    /// Creates a new RPC provider for mainnet with default settings.
    #[must_use]
    pub fn mainnet() -> Self {
        Self::new(RpcConfig::default())
    }

    /// Creates a new RPC provider for devnet.
    #[must_use]
    pub fn devnet() -> Self {
        Self::new(RpcConfig::devnet())
    }

    /// Creates a new RPC provider for localhost.
    #[must_use]
    pub fn localhost() -> Self {
        Self::new(RpcConfig::localhost())
    }

    /// Returns the current active endpoint.
    pub async fn current_endpoint(&self) -> String {
        let idx = *self.current_endpoint_idx.read().await;
        let endpoints = self.config.all_endpoints();
        endpoints.get(idx).unwrap_or(&endpoints[0]).to_string()
    }

    /// Returns the time limit of each request.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.config.timeout
    }

    /// Returns the WebSocket URL of the primary endpoint, by the convention of
    /// Solana: the same host, and the next port if there is one.
    #[must_use]
    pub fn websocket_url(&self) -> String {
        websocket_url(&self.config.primary_url)
    }

    /// Gets an RPC client for the current endpoint.
    async fn get_client(&self) -> RpcClient {
        let endpoint = self.current_endpoint().await;
        let commitment = match self.config.commitment {
            CommitmentLevel::Processed => CommitmentConfig::processed(),
            CommitmentLevel::Confirmed => CommitmentConfig::confirmed(),
            CommitmentLevel::Finalized => CommitmentConfig::finalized(),
        };
        RpcClient::new_with_timeout_and_commitment(endpoint, self.config.timeout, commitment)
    }

    /// Rotates to the next healthy endpoint.
    pub(crate) async fn rotate_endpoint(&self) {
        let endpoints = self.config.all_endpoints();
        let mut idx = self.current_endpoint_idx.write().await;

        for i in 1..=endpoints.len() {
            let next_idx = (*idx + i) % endpoints.len();
            let endpoint = endpoints[next_idx];

            if self.health.is_healthy(endpoint).await {
                info!(
                    from = endpoints[*idx],
                    to = endpoint,
                    "Rotating to new RPC endpoint"
                );
                *idx = next_idx;
                return;
            }
        }

        // All endpoints unhealthy, try the next one anyway
        *idx = (*idx + 1) % endpoints.len();
        warn!("All endpoints unhealthy, rotating anyway");
    }

    /// Executes a request with retry and failover logic.
    async fn execute_with_retry<T, F, Fut>(&self, operation: F) -> Result<T>
    where
        F: Fn(RpcClient) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let mut last_error = None;
        let mut retry_count = 0;

        while retry_count <= self.config.max_retries {
            let endpoint = self.current_endpoint().await;
            let client = self.get_client().await;
            let start = Instant::now();

            match operation(client).await {
                Ok(result) => {
                    let elapsed = start.elapsed().as_millis() as f64;
                    self.health.record_success(&endpoint, elapsed).await;
                    return Ok(result);
                }
                Err(e) => {
                    warn!(
                        endpoint = endpoint,
                        retry = retry_count,
                        error = %e,
                        "RPC request failed"
                    );
                    self.health.record_failure(&endpoint).await;
                    last_error = Some(e);

                    // Rotate endpoint on failure
                    self.rotate_endpoint().await;

                    // Exponential backoff
                    if retry_count < self.config.max_retries {
                        let delay = calculate_backoff(
                            retry_count,
                            self.config.retry_base_delay_ms,
                            self.config.retry_max_delay_ms,
                        );
                        debug!(delay_ms = delay, "Waiting before retry");
                        sleep(Duration::from_millis(delay)).await;
                    }

                    retry_count += 1;
                }
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("Unknown error")))
    }

    /// Gets the current slot.
    pub async fn get_slot(&self) -> Result<u64> {
        self.execute_with_retry(|client| async move {
            client.get_slot().await.context("Failed to get slot")
        })
        .await
    }

    /// Gets the current block height.
    pub async fn get_block_height(&self) -> Result<u64> {
        self.execute_with_retry(|client| async move {
            client
                .get_block_height()
                .await
                .context("Failed to get block height")
        })
        .await
    }

    /// Gets account data for a given address.
    ///
    /// # Errors
    /// Returns [`AccountNotFound`] if the account does not exist, or another
    /// error if every endpoint fails.
    pub async fn get_account(&self, address: &Pubkey) -> Result<Account> {
        let addr = *address;
        let account = self
            .execute_with_retry(|client| async move {
                client
                    .get_account_with_commitment(&addr, client.commitment())
                    .await
                    .map(|response| response.value)
                    .context("Failed to get account")
            })
            .await?;
        Ok(account.ok_or(AccountNotFound(addr))?)
    }

    /// Gets account data by address string.
    pub async fn get_account_by_address(&self, address: &str) -> Result<Account> {
        let pubkey = Pubkey::from_str(address).context("Invalid pubkey")?;
        self.get_account(&pubkey).await
    }

    /// Gets multiple accounts.
    pub async fn get_multiple_accounts(
        &self,
        addresses: &[Pubkey],
    ) -> Result<Vec<Option<Account>>> {
        let addrs = addresses.to_vec();
        self.execute_with_retry(|client| {
            let addrs = addrs.clone();
            async move {
                client
                    .get_multiple_accounts(&addrs)
                    .await
                    .context("Failed to get multiple accounts")
            }
        })
        .await
    }

    /// Gets the token accounts of a wallet for one token program.
    pub async fn get_token_balances(
        &self,
        owner: &Pubkey,
        token_program: &Pubkey,
    ) -> Result<Vec<TokenBalance>> {
        let (owner, program) = (*owner, *token_program);
        let accounts = self
            .execute_with_retry(|client| async move {
                client
                    .get_token_accounts_by_owner(&owner, TokenAccountsFilter::ProgramId(program))
                    .await
                    .context("Failed to get token accounts")
            })
            .await?;

        accounts
            .iter()
            .map(|keyed| {
                let data = serde_json::to_value(&keyed.account.data)?;
                TokenBalance::from_parsed(&data)
                    .with_context(|| format!("Unexpected token account: {}", keyed.pubkey))
            })
            .collect()
    }

    /// Gets the balance of an account in lamports.
    pub async fn get_balance(&self, address: &Pubkey) -> Result<u64> {
        let addr = *address;
        self.execute_with_retry(|client| async move {
            client
                .get_balance(&addr)
                .await
                .context("Failed to get balance")
        })
        .await
    }

    /// Gets a recent blockhash, and the last block height where it is valid.
    pub async fn get_latest_blockhash(&self) -> Result<(Hash, u64)> {
        self.execute_with_retry(|client| async move {
            client
                .get_latest_blockhash_with_commitment(client.commitment())
                .await
                .context("Failed to get latest blockhash")
        })
        .await
    }

    /// Gets the status of a transaction.
    pub async fn get_transaction_status(&self, signature: &Signature) -> Result<TransactionStatus> {
        let signature = *signature;
        self.execute_with_retry(|client| async move {
            // First the height: a transaction missing after it was not included before
            let block_height = client
                .get_block_height()
                .await
                .context("Failed to get block height")?;
            let status = client
                .get_signature_statuses_with_history(&[signature])
                .await
                .context("Failed to get the transaction status")?
                .value
                .into_iter()
                .next()
                .flatten();
            Ok(TransactionStatus {
                block_height,
                found: status.is_some(),
                result: status
                    .filter(|s| s.satisfies_commitment(CommitmentConfig::confirmed()))
                    .map(|s| s.err.map_or(Ok(()), Err)),
            })
        })
        .await
    }

    /// Gets what a confirmed transaction did.
    pub async fn get_transaction_effects(
        &self,
        signature: &Signature,
    ) -> Result<TransactionEffects> {
        self.read_transaction(signature, TransactionEffects::from_json)
            .await
    }

    /// Gets the wallet that signed and paid a confirmed transaction.
    pub async fn get_transaction_payer(&self, signature: &Signature) -> Result<Pubkey> {
        self.read_transaction(signature, payer_from_json).await
    }

    async fn read_transaction<T>(
        &self,
        signature: &Signature,
        read: impl Fn(&serde_json::Value) -> Option<T>,
    ) -> Result<T> {
        let read = &read;
        let params = serde_json::json!([
            signature.to_string(),
            {
                "encoding": "json",
                "commitment": "confirmed",
                "maxSupportedTransactionVersion": 0
            }
        ]);
        self.execute_with_retry(|client| {
            let params = params.clone();
            async move {
                let transaction: serde_json::Value = client
                    .send(RpcRequest::GetTransaction, params)
                    .await
                    .context("Failed to get the transaction")?;
                read(&transaction).context("The transaction is not available yet")
            }
        })
        .await
    }

    /// Gets the priority fees paid lately to write in some accounts, in
    /// micro-lamports per compute unit.
    pub async fn get_priority_fees(&self, accounts: &[Pubkey]) -> Result<Vec<u64>> {
        self.execute_with_retry(|client| async move {
            Ok(client
                .get_recent_prioritization_fees(accounts)
                .await
                .context("Failed to get the priority fees")?
                .into_iter()
                .map(|fee| fee.prioritization_fee)
                .collect())
        })
        .await
    }

    /// Gets the health status of all endpoints.
    pub async fn get_health_status(&self) -> HashMap<String, super::EndpointHealth> {
        self.health.get_all_health().await
    }

    /// Performs a health check on all endpoints.
    pub async fn check_all_endpoints(&self) {
        let endpoints = self.config.all_endpoints();
        for endpoint in endpoints {
            let _ = self.health.check_endpoint(endpoint).await;
        }
    }

    /// Simulates a transaction. It needs neither signatures nor a blockhash.
    pub async fn simulate_transaction(
        &self,
        transaction: &Transaction,
    ) -> Result<RpcSimulateTransactionResult> {
        self.execute_with_retry(|client| async move {
            let config = RpcSimulateTransactionConfig {
                sig_verify: false,
                replace_recent_blockhash: true,
                commitment: Some(client.commitment()),
                ..RpcSimulateTransactionConfig::default()
            };
            Ok(client
                .simulate_transaction_with_config(transaction, config)
                .await
                .context("Failed to simulate transaction")?
                .value)
        })
        .await
    }

    /// Sends a signed transaction once, without checks. Sending the same one again
    /// is safe: its signature can only be included once.
    pub async fn send_transaction(&self, transaction: &Transaction) -> Result<()> {
        let config = RpcSendTransactionConfig {
            skip_preflight: true,
            max_retries: Some(0),
            ..RpcSendTransactionConfig::default()
        };
        let client = self.get_client().await;
        match client
            .send_transaction_with_config(transaction, config)
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => {
                self.rotate_endpoint().await;
                Err(e).context("Failed to send transaction")
            }
        }
    }
}

/// Where a transaction is.
#[derive(Debug, Clone)]
pub struct TransactionStatus {
    /// Block height when it was looked for.
    pub block_height: u64,
    /// Whether some block has it, even if it is not confirmed.
    pub found: bool,
    /// Its result, once confirmed.
    pub result: Option<Result<(), TransactionError>>,
}

/// What a transaction did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransactionEffects {
    /// Fee paid, in lamports, with the priority fee.
    pub fee: u64,
    /// Changes of the token balances, by owner and mint.
    pub token_changes: HashMap<(Pubkey, Pubkey), i128>,
}

impl TransactionEffects {
    fn from_json(transaction: &serde_json::Value) -> Option<Self> {
        let meta = transaction.get("meta")?;
        let mut effects = Self {
            fee: meta.get("fee")?.as_u64()?,
            ..Self::default()
        };
        for (field, sign) in [("preTokenBalances", -1), ("postTokenBalances", 1)] {
            for balance in meta.get(field)?.as_array()? {
                let owner = balance.get("owner")?.as_str()?.parse().ok()?;
                let mint = balance.get("mint")?.as_str()?.parse().ok()?;
                let amount = balance.pointer("/uiTokenAmount/amount")?.as_str()?;
                *effects.token_changes.entry((owner, mint)).or_default() +=
                    sign * amount.parse::<i128>().ok()?;
            }
        }
        Some(effects)
    }

    /// Amount of a pool token that the wallet received, or paid if negative.
    ///
    /// Wrapped SOL goes through temporary accounts that are closed in the same
    /// transaction, so it is measured in the pool.
    #[must_use]
    pub fn received(&self, wallet: &Pubkey, pool: &Pubkey, mint: &Pubkey) -> i128 {
        let change = |owner: &Pubkey| {
            self.token_changes
                .get(&(*owner, *mint))
                .copied()
                .unwrap_or_default()
        };
        if *mint == NATIVE_MINT {
            -change(pool)
        } else {
            change(wallet)
        }
    }
}

/// Mint of wrapped SOL.
pub const NATIVE_MINT: Pubkey =
    Pubkey::from_str_const("So11111111111111111111111111111111111111112");

/// The first account of a transaction is the one that pays it.
fn payer_from_json(transaction: &serde_json::Value) -> Option<Pubkey> {
    transaction
        .pointer("/transaction/message/accountKeys/0")?
        .as_str()?
        .parse()
        .ok()
}

fn websocket_url(url: &str) -> String {
    let url = url.replacen("http", "ws", 1);
    let Some((scheme, rest)) = url.split_once("://") else {
        return url;
    };
    let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let next = host
        .rsplit_once(':')
        .and_then(|(name, port)| Some((name, port.parse::<u16>().ok()?.checked_add(1)?)));
    match next {
        Some((name, port)) => format!("{scheme}://{name}:{port}{}", path.trim_end_matches('/')),
        None => url,
    }
}

/// Calculates exponential backoff delay.
fn calculate_backoff(retry: u32, base_ms: u64, max_ms: u64) -> u64 {
    base_ms
        .saturating_mul(2u64.saturating_pow(retry))
        .min(max_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_backoff() {
        assert_eq!(calculate_backoff(0, 100, 5000), 100);
        assert_eq!(calculate_backoff(1, 100, 5000), 200);
        assert_eq!(calculate_backoff(2, 100, 5000), 400);
        assert_eq!(calculate_backoff(3, 100, 5000), 800);
        assert_eq!(calculate_backoff(10, 100, 5000), 5000); // Capped at max
        assert_eq!(calculate_backoff(200, 100, 5000), 5000);
    }

    #[test]
    fn parses_token_accounts() {
        let mint = Pubkey::new_unique();
        let data = serde_json::json!({
            "program": "spl-token",
            "parsed": {"type": "account", "info": {
                "mint": mint.to_string(),
                "tokenAmount": {"amount": "1", "decimals": 0, "uiAmountString": "1"}
            }}
        });

        assert_eq!(
            TokenBalance::from_parsed(&data),
            Some(TokenBalance {
                mint,
                amount: 1,
                decimals: 0
            })
        );
        assert_eq!(TokenBalance::from_parsed(&serde_json::json!({})), None);
    }

    #[test]
    fn websocket_urls_follow_the_convention() {
        for (http, ws) in [
            (
                "https://api.devnet.solana.com",
                "wss://api.devnet.solana.com",
            ),
            ("http://127.0.0.1:8899", "ws://127.0.0.1:8900"),
            ("http://127.0.0.1:8899/rpc", "ws://127.0.0.1:8900/rpc"),
            (
                "https://rpc.example.com/?api-key=a",
                "wss://rpc.example.com/?api-key=a",
            ),
        ] {
            assert_eq!(websocket_url(http), ws);
        }
    }

    #[test]
    fn the_first_account_pays() {
        let payer = Pubkey::new_unique();
        let keys = [payer.to_string(), Pubkey::new_unique().to_string()];
        let transaction =
            serde_json::json!({"transaction": {"message": {"accountKeys": keys}}, "meta": {}});
        assert_eq!(payer_from_json(&transaction), Some(payer));
        assert_eq!(payer_from_json(&serde_json::Value::Null), None);
    }

    #[test]
    fn effects_measure_wrapped_sol_in_the_pool() {
        let (wallet, pool, usdc) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let balance = |owner: Pubkey, mint: Pubkey, amount: &str| {
            serde_json::json!({
                "owner": owner.to_string(), "mint": mint.to_string(),
                "uiTokenAmount": {"amount": amount}
            })
        };
        let transaction = serde_json::json!({"meta": {
            "fee": 5000,
            "preTokenBalances": [
                balance(pool, NATIVE_MINT, "100"),
                balance(pool, usdc, "1000"),
            ],
            // The wallet had no USDC account before
            "postTokenBalances": [
                balance(pool, NATIVE_MINT, "70"),
                balance(pool, usdc, "1200"),
                balance(wallet, usdc, "5"),
            ]
        }});

        let effects = TransactionEffects::from_json(&transaction).unwrap();

        assert_eq!(effects.fee, 5000);
        assert_eq!(effects.received(&wallet, &pool, &NATIVE_MINT), 30);
        assert_eq!(effects.received(&wallet, &pool, &usdc), 5);
        assert_eq!(
            TransactionEffects::from_json(&serde_json::Value::Null),
            None
        );
    }

    #[tokio::test]
    async fn test_provider_creation() {
        let provider = RpcProvider::mainnet();
        let endpoint = provider.current_endpoint().await;
        assert!(endpoint.contains("mainnet"));
    }

    #[tokio::test]
    async fn test_devnet_provider() {
        let provider = RpcProvider::devnet();
        let endpoint = provider.current_endpoint().await;
        assert!(endpoint.contains("devnet"));
    }
}
