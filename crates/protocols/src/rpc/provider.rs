//! RPC provider with automatic failover and retry logic.

use super::{CommitmentLevel, HealthChecker, RpcConfig};
use anyhow::{Context, Result};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::CommitmentConfig;
use solana_client::rpc_request::TokenAccountsFilter;
use solana_sdk::account::Account;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::Signature;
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
    async fn rotate_endpoint(&self) {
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

    /// Gets the latest blockhash.
    pub async fn get_latest_blockhash(&self) -> Result<solana_sdk::hash::Hash> {
        self.execute_with_retry(|client| async move {
            client
                .get_latest_blockhash()
                .await
                .context("Failed to get latest blockhash")
        })
        .await
    }

    /// Gets transaction status.
    pub async fn get_signature_status(
        &self,
        signature: &Signature,
    ) -> Result<Option<solana_sdk::transaction::TransactionError>> {
        let sig = *signature;
        self.execute_with_retry(|client| async move {
            let statuses = client
                .get_signature_statuses(&[sig])
                .await
                .context("Failed to get signature status")?;

            Ok(statuses
                .value
                .first()
                .and_then(|s| s.as_ref().and_then(|status| status.err.clone())))
        })
        .await
    }

    /// Gets the health status of all endpoints.
    pub async fn get_health_status(
        &self,
    ) -> std::collections::HashMap<String, super::EndpointHealth> {
        self.health.get_all_health().await
    }

    /// Performs a health check on all endpoints.
    pub async fn check_all_endpoints(&self) {
        let endpoints = self.config.all_endpoints();
        for endpoint in endpoints {
            let _ = self.health.check_endpoint(endpoint).await;
        }
    }

    /// Simulates a transaction without broadcasting.
    pub async fn simulate_transaction(
        &self,
        transaction: &solana_sdk::transaction::Transaction,
    ) -> Result<solana_client::rpc_response::RpcSimulateTransactionResult> {
        let tx = transaction.clone();
        self.execute_with_retry(|client| {
            let tx = tx.clone();
            async move {
                let response = client
                    .simulate_transaction(&tx)
                    .await
                    .context("Failed to simulate transaction")?;
                Ok(response.value)
            }
        })
        .await
    }

    /// Sends and confirms a transaction.
    pub async fn send_and_confirm_transaction(
        &self,
        transaction: &solana_sdk::transaction::Transaction,
    ) -> Result<Signature> {
        let tx = transaction.clone();
        self.execute_with_retry(|client| {
            let tx = tx.clone();
            async move {
                client
                    .send_and_confirm_transaction(&tx)
                    .await
                    .context("Failed to send and confirm transaction")
            }
        })
        .await
    }

    /// Sends a transaction without waiting for confirmation.
    pub async fn send_transaction(
        &self,
        transaction: &solana_sdk::transaction::Transaction,
    ) -> Result<Signature> {
        let tx = transaction.clone();
        self.execute_with_retry(|client| {
            let tx = tx.clone();
            async move {
                client
                    .send_transaction(&tx)
                    .await
                    .context("Failed to send transaction")
            }
        })
        .await
    }
}

/// Calculates exponential backoff delay.
fn calculate_backoff(retry: u32, base_ms: u64, max_ms: u64) -> u64 {
    let delay = base_ms * 2u64.pow(retry);
    delay.min(max_ms)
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
