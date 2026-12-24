//! Alert notification channels.

use super::Alert;
use async_trait::async_trait;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{error, info};

/// Trait for alert notification channels.
#[async_trait]
pub trait Notifier: Send + Sync {
    /// Sends an alert through this channel.
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()>;

    /// Returns the name of this notifier.
    fn name(&self) -> &str;
}

/// Console notifier - prints alerts to stdout.
pub struct ConsoleNotifier;

#[async_trait]
impl Notifier for ConsoleNotifier {
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()> {
        println!("{}", alert.format());
        Ok(())
    }

    fn name(&self) -> &str {
        "console"
    }
}

/// File notifier - writes alerts to a log file.
pub struct FileNotifier {
    /// Path to the log file.
    path: PathBuf,
}

impl FileNotifier {
    /// Creates a new file notifier.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

#[async_trait]
impl Notifier for FileNotifier {
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;

        writeln!(file, "{}", serde_json::to_string(alert)?)?;

        Ok(())
    }

    fn name(&self) -> &str {
        "file"
    }
}

/// Webhook notifier - sends alerts to an HTTP endpoint.
pub struct WebhookNotifier {
    /// Webhook URL. It usually embeds a secret token: never log it.
    url: String,
    /// HTTP client.
    client: reqwest::Client,
}

impl WebhookNotifier {
    /// Creates a new webhook notifier.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl Notifier for WebhookNotifier {
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()> {
        // Build webhook payload
        let payload = serde_json::json!({
            "text": alert.format(),
            "alert": alert,
        });

        post_json(&self.client, &self.url, &payload).await?;

        info!(alert_id = %alert.id, "Webhook notification sent");

        Ok(())
    }

    fn name(&self) -> &str {
        "webhook"
    }
}

/// Telegram notifier - sends alerts to a chat through a bot.
pub struct TelegramNotifier {
    /// Method URL. It includes the bot token: never log it.
    url: String,
    /// Destination chat.
    chat_id: String,
    /// HTTP client.
    client: reqwest::Client,
}

impl TelegramNotifier {
    /// Creates a new Telegram notifier.
    pub fn new(bot_token: &str, chat_id: impl Into<String>) -> Self {
        Self {
            url: format!("https://api.telegram.org/bot{bot_token}/sendMessage"),
            chat_id: chat_id.into(),
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl Notifier for TelegramNotifier {
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()> {
        let payload = serde_json::json!({
            "chat_id": self.chat_id,
            "text": alert.format(),
            "disable_web_page_preview": true,
        });
        post_json(&self.client, &self.url, &payload).await
    }

    fn name(&self) -> &str {
        "telegram"
    }
}

/// Discord notifier - sends alerts to a channel webhook.
pub struct DiscordNotifier {
    /// Webhook URL. It includes a secret token: never log it.
    url: String,
    /// HTTP client.
    client: reqwest::Client,
}

impl DiscordNotifier {
    /// Creates a new Discord notifier.
    pub fn new(webhook_url: impl Into<String>) -> Self {
        Self {
            url: webhook_url.into(),
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl Notifier for DiscordNotifier {
    async fn notify(&self, alert: &Alert) -> anyhow::Result<()> {
        let payload = serde_json::json!({
            "content": alert.format(),
            "allowed_mentions": {"parse": []},
        });
        post_json(&self.client, &self.url, &payload).await
    }

    fn name(&self) -> &str {
        "discord"
    }
}

/// Posts a JSON payload. Errors never include the URL, which usually has a secret.
async fn post_json(
    client: &reqwest::Client,
    url: &str,
    payload: &serde_json::Value,
) -> anyhow::Result<()> {
    client
        .post(url)
        .timeout(Duration::from_secs(10))
        .json(payload)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    Ok(())
}

/// Multi-channel notifier that sends to multiple channels.
pub struct MultiNotifier {
    /// List of notifiers.
    notifiers: Vec<Box<dyn Notifier>>,
}

impl MultiNotifier {
    /// Creates a new multi-notifier.
    #[must_use]
    pub fn new() -> Self {
        Self {
            notifiers: Vec::new(),
        }
    }

    /// Adds a notifier.
    pub fn add<N: Notifier + 'static>(&mut self, notifier: N) {
        self.notifiers.push(Box::new(notifier));
    }

    /// Sends an alert to all channels.
    pub async fn notify_all(&self, alert: &Alert) {
        for notifier in &self.notifiers {
            if let Err(e) = notifier.notify(alert).await {
                error!(
                    notifier = notifier.name(),
                    error = %e,
                    "Failed to send notification"
                );
            }
        }
    }
}

impl Default for MultiNotifier {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::{AlertLevel, AlertType};

    #[tokio::test]
    async fn test_console_notifier() {
        let notifier = ConsoleNotifier;
        let alert = Alert::new(AlertLevel::Info, AlertType::RangeEntry, "Test alert");

        let result = notifier.notify(&alert).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn webhook_failure_is_reported_without_leaking_the_url() {
        let notifier = WebhookNotifier::new("http://127.0.0.1:1/secret-token");
        let alert = Alert::new(AlertLevel::Info, AlertType::RangeEntry, "Test alert");

        let err = notifier.notify(&alert).await.unwrap_err();

        assert!(!format!("{err:?}").contains("secret-token"));
    }

    /// Answers one request with `status` and returns its body.
    async fn serve_once(status: &str) -> (String, tokio::task::JoinHandle<serde_json::Value>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/secret-token", listener.local_addr().unwrap());
        let response = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0; 4096];
                let read = stream.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&request);
                if let Some((_, body)) = text.split_once("\r\n\r\n")
                    && let Ok(json) = serde_json::from_str(body)
                {
                    stream.write_all(response.as_bytes()).await.unwrap();
                    return json;
                }
                assert!(read > 0, "connection closed without a body");
            }
        });
        (url, server)
    }

    #[tokio::test]
    async fn telegram_and_discord_send_the_alert() {
        let alert = Alert::new(AlertLevel::Info, AlertType::RangeEntry, "Test alert");

        let (url, server) = serve_once("200 OK").await;
        let telegram = TelegramNotifier {
            url,
            ..TelegramNotifier::new("token", "42")
        };
        telegram.notify(&alert).await.unwrap();
        let body = server.await.unwrap();
        assert_eq!(body["chat_id"], "42");
        assert_eq!(body["text"], alert.format());

        let (url, server) = serve_once("204 No Content").await;
        DiscordNotifier::new(url).notify(&alert).await.unwrap();
        assert_eq!(server.await.unwrap()["content"], alert.format());
    }

    #[tokio::test]
    async fn rejected_messages_are_errors() {
        let alert = Alert::new(AlertLevel::Info, AlertType::RangeEntry, "Test alert");
        let (url, _server) = serve_once("401 Unauthorized").await;

        let err = DiscordNotifier::new(url).notify(&alert).await.unwrap_err();

        let debug = format!("{err:?}");
        assert!(debug.contains("401") && !debug.contains("secret-token"));
    }
}
