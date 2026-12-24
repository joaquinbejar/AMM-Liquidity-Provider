//! WebSocket account listener for real-time updates.

use anyhow::Context;
use futures::StreamExt;
use futures::stream::select_all;
use solana_client::nonblocking::pubsub_client::PubsubClient;
use solana_client::rpc_config::{CommitmentConfig, RpcAccountInfoConfig, UiAccountEncoding};
use solana_sdk::account::Account;
use solana_sdk::pubkey::Pubkey;
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;
use tracing::{debug, warn};

/// Longest time between connections.
const MAX_DELAY: Duration = Duration::from_secs(60);

/// A change of an account.
#[derive(Debug, Clone)]
pub struct AccountUpdate {
    /// Account address.
    pub address: Pubkey,
    /// Slot of the update.
    pub slot: u64,
    /// New state.
    pub account: Account,
}

/// Listener for account changes via WebSocket.
pub struct AccountListener {
    url: String,
}

impl AccountListener {
    /// Creates a listener of a WebSocket endpoint.
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    /// Sends the changes of a set of accounts, that can change too. It connects
    /// again when the connection is lost, and ends when nobody receives them or sets
    /// the accounts.
    pub async fn run(
        &self,
        mut accounts: watch::Receiver<BTreeSet<Pubkey>>,
        updates: mpsc::Sender<AccountUpdate>,
    ) {
        // It panics if the dependencies bring several providers and none was chosen
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let mut delay = Duration::from_secs(1);
        while !updates.is_closed() && accounts.has_changed().is_ok() {
            let addresses = accounts.borrow_and_update().clone();
            if addresses.is_empty() {
                if accounts.changed().await.is_err() {
                    return;
                }
                continue;
            }
            match self.listen(&addresses, &mut accounts, &updates).await {
                Ok(()) => delay = Duration::from_secs(1),
                Err(e) => {
                    // The URL can have a key: it is not logged
                    warn!(error = %format!("{e:#}"), ?delay, "WebSocket lost, connecting again");
                    sleep(delay).await;
                    delay = (delay * 2).min(MAX_DELAY);
                }
            }
        }
    }

    /// Listens until the set of accounts changes or nobody receives the updates.
    async fn listen(
        &self,
        addresses: &BTreeSet<Pubkey>,
        accounts: &mut watch::Receiver<BTreeSet<Pubkey>>,
        updates: &mpsc::Sender<AccountUpdate>,
    ) -> anyhow::Result<()> {
        let client = PubsubClient::new(&self.url)
            .await
            .map_err(|_| anyhow::anyhow!("cannot connect"))?;
        let config = RpcAccountInfoConfig {
            encoding: Some(UiAccountEncoding::Base64),
            commitment: Some(CommitmentConfig::confirmed()),
            ..RpcAccountInfoConfig::default()
        };

        let mut streams = Vec::with_capacity(addresses.len());
        for address in addresses {
            let (stream, _) = client
                .account_subscribe(address, Some(config.clone()))
                .await
                .context("cannot subscribe")?;
            streams.push(stream.map(move |response| (*address, response)));
        }
        debug!(accounts = addresses.len(), "Listening to account changes");

        let mut changes = select_all(streams);
        loop {
            let (address, response) = tokio::select! {
                _ = accounts.changed() => return Ok(()),
                change = changes.next() => change.context("connection closed")?,
            };
            let Some(account) = response.value.to_account() else {
                continue;
            };
            let update = AccountUpdate {
                address,
                slot: response.context.slot,
                account,
            };
            if updates.send(update).await.is_err() {
                return Ok(());
            }
        }
    }
}
