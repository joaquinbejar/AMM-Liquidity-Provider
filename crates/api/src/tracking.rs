//! Wiring of the position monitor: prices, alert channels and WebSocket events.

use crate::models::PositionResponse;
use crate::state::{AlertUpdate, PositionUpdate};
use async_trait::async_trait;
use clmm_lp_data::prelude::JupiterProvider;
use clmm_lp_execution::prelude::{
    Alert, DiscordNotifier, MonitorConfig, MonitorEvent, PositionMonitor, PriceSource,
    TelegramNotifier, WebhookNotifier,
};
use clmm_lp_protocols::prelude::RpcProvider;
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Configuration of the wallet tracking.
#[derive(Clone, Default)]
pub struct TrackingConfig {
    /// Wallets to follow. Only their addresses: tracking never signs anything.
    pub wallets: Vec<Pubkey>,
    /// Monitor configuration.
    pub monitor: MonitorConfig,
    /// Jupiter API key, for higher limits.
    pub jupiter_api_key: Option<String>,
    /// Other price API with the format of Jupiter Price v3.
    pub jupiter_api_url: Option<String>,
    /// Telegram bot token and chat.
    pub telegram: Option<(String, String)>,
    /// Discord webhook.
    pub discord_webhook_url: Option<String>,
    /// Generic webhook.
    pub webhook_url: Option<String>,
    /// WebSocket endpoint of Solana. By default, the one of the RPC.
    pub websocket_url: Option<String>,
}

impl fmt::Debug for TrackingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackingConfig")
            .field("wallets", &self.wallets)
            .field("monitor", &self.monitor)
            .field("jupiter_api_key", &self.jupiter_api_key.is_some())
            .field("telegram", &self.telegram.is_some())
            .field("discord", &self.discord_webhook_url.is_some())
            .field("webhook", &self.webhook_url.is_some())
            .field("websocket_url", &self.websocket_url.is_some())
            .finish_non_exhaustive()
    }
}

/// USD prices from Jupiter.
struct JupiterPrices(JupiterProvider);

#[async_trait]
impl PriceSource for JupiterPrices {
    async fn usd_prices(&self, mints: &[Pubkey]) -> anyhow::Result<HashMap<Pubkey, Decimal>> {
        let mints: Vec<String> = mints.iter().map(Pubkey::to_string).collect();
        let prices = self.0.get_prices(&mints).await?;
        Ok(prices
            .into_iter()
            .filter_map(|(mint, price)| Some((mint.parse().ok()?, price)))
            .collect())
    }
}

/// Creates the source of USD prices.
pub(crate) fn jupiter(config: &TrackingConfig) -> Arc<dyn PriceSource> {
    let mut jupiter = match &config.jupiter_api_key {
        Some(key) => JupiterProvider::with_api_key(key.clone()),
        None => JupiterProvider::new(),
    };
    if let Some(url) = &config.jupiter_api_url {
        jupiter = jupiter.with_base_url(url.clone());
    }
    Arc::new(JupiterPrices(jupiter))
}

/// Builds the monitor, sending its events to the WebSocket channels.
pub(crate) fn build_monitor(
    provider: Arc<RpcProvider>,
    prices: Arc<dyn PriceSource>,
    config: &TrackingConfig,
    positions: broadcast::Sender<PositionUpdate>,
    alerts: broadcast::Sender<AlertUpdate>,
) -> PositionMonitor {
    let mut monitor = PositionMonitor::new(provider, config.monitor.clone())
        .with_wallets(config.wallets.clone())
        .with_prices(prices)
        .with_event_callback(move |event| {
            // Sending only fails when nobody is listening
            match event {
                MonitorEvent::Updated(position) => {
                    let _ = positions.send(PositionUpdate {
                        update_type: "position_update".to_string(),
                        position_address: position.address.to_string(),
                        timestamp: position.last_updated,
                        data: serde_json::json!(PositionResponse::from(position.as_ref())),
                    });
                }
                MonitorEvent::Removed(address) => {
                    let _ = positions.send(PositionUpdate {
                        update_type: "position_removed".to_string(),
                        position_address: address.to_string(),
                        timestamp: chrono::Utc::now(),
                        data: serde_json::Value::Null,
                    });
                }
                MonitorEvent::Alert(alert) => {
                    let _ = alerts.send(alert_update(*alert));
                }
            }
        });

    if let Some((token, chat)) = &config.telegram {
        monitor = monitor.with_notifier(TelegramNotifier::new(token, chat.clone()));
    }
    if let Some(url) = &config.discord_webhook_url {
        monitor = monitor.with_notifier(DiscordNotifier::new(url.clone()));
    }
    if let Some(url) = &config.webhook_url {
        monitor = monitor.with_notifier(WebhookNotifier::new(url.clone()));
    }
    monitor
}

fn alert_update(alert: Alert) -> AlertUpdate {
    AlertUpdate {
        level: format!("{:?}", alert.level).to_lowercase(),
        message: alert.message,
        timestamp: alert.timestamp,
        position_address: alert.position,
    }
}
