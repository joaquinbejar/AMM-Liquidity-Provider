//! GeckoTerminal provider for the history of a pool.
//!
//! It gives the price and the volume of one pool, not of the whole market, and
//! needs no API key.

use anyhow::{Context, Result, bail};
use reqwest::Client;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

const API_URL: &str = "https://api.geckoterminal.com/api/v2";

/// Duration of each candle.
const HOUR: u64 = 3600;

/// Candles allowed per request.
const PAGE_SIZE: usize = 1000;

/// One hour of a pool. Hours without trades keep the price and have no volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolCandle {
    /// Start of the hour, as a Unix timestamp.
    pub timestamp: u64,
    /// Last price of token A in token B.
    pub close: Decimal,
    /// Volume in token B.
    pub volume_b: Decimal,
}

/// Hourly history of a pool.
#[derive(Debug, Clone)]
pub struct PoolHistory {
    /// Symbol of token A.
    pub symbol_a: String,
    /// Symbol of token B.
    pub symbol_b: String,
    /// Candles without gaps, oldest first.
    pub candles: Vec<PoolCandle>,
}

#[derive(Deserialize)]
struct Response {
    data: Data,
    meta: Meta,
}

#[derive(Deserialize)]
struct Data {
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    /// Timestamp, open, high, low, close and volume. Newest first.
    ohlcv_list: Vec<(u64, f64, f64, f64, f64, f64)>,
}

#[derive(Deserialize)]
struct Meta {
    base: TokenInfo,
    quote: TokenInfo,
}

#[derive(Deserialize)]
struct TokenInfo {
    symbol: String,
    address: String,
}

/// Provider for the GeckoTerminal API.
pub struct GeckoTerminalProvider {
    client: Client,
    base_url: String,
}

impl Default for GeckoTerminalProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GeckoTerminalProvider {
    /// Creates a new provider.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: Client::new(),
            base_url: API_URL.to_string(),
        }
    }

    /// Sets a custom base URL (useful for testing).
    #[must_use]
    pub fn with_base_url(mut self, url: String) -> Self {
        self.base_url = url;
        self
    }

    /// Fetches the hourly history of a Solana pool between two Unix timestamps.
    ///
    /// `mint_a` is the token to price: the token A of the pool.
    ///
    /// # Errors
    /// Returns an error if a request fails or there is no data.
    pub async fn get_pool_history(
        &self,
        pool: &str,
        mint_a: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<PoolHistory> {
        let mut candles = BTreeMap::new();
        let mut symbols = None;
        let mut before = end_time;

        while before > start_time {
            let url = format!(
                "{}/networks/solana/pools/{pool}/ohlcv/hour?limit={PAGE_SIZE}\
                 &currency=token&token={mint_a}&before_timestamp={before}",
                self.base_url
            );
            let response = self
                .client
                .get(url)
                .timeout(Duration::from_secs(20))
                .send()
                .await?;

            // It must not look like the pool is newer than it is
            if response.status().as_u16() == 429 {
                bail!("GeckoTerminal does not accept more requests for now: try again in a minute");
            }
            // Without a subscription only the last months are available
            if !candles.is_empty() && response.status().is_client_error() {
                break;
            }
            let page: Response = response.error_for_status()?.json().await?;

            if page.meta.base.address != mint_a {
                bail!("GeckoTerminal returned the price of another token");
            }
            symbols = Some((page.meta.base.symbol, page.meta.quote.symbol));

            let list = page.data.attributes.ohlcv_list;
            let Some(oldest) = list.iter().map(|c| c.0).min() else {
                break;
            };
            let count = list.len();
            for (timestamp, _, _, _, close, volume) in list {
                if (start_time..=end_time).contains(&timestamp) {
                    let close = Decimal::try_from(close).context("Invalid price")?;
                    let volume = Decimal::try_from(volume).context("Invalid volume")?;
                    candles.insert(timestamp, (close, volume));
                }
            }
            if count < PAGE_SIZE || oldest >= before {
                break;
            }
            before = oldest;
        }

        let (symbol_a, symbol_b) = symbols.context("Empty period")?;
        if candles.is_empty() {
            bail!("GeckoTerminal has no data of this pool for the period");
        }
        Ok(PoolHistory {
            symbol_a,
            symbol_b,
            candles: fill_gaps(&candles),
        })
    }
}

/// Adds the hours without trades.
fn fill_gaps(candles: &BTreeMap<u64, (Decimal, Decimal)>) -> Vec<PoolCandle> {
    let mut filled: Vec<PoolCandle> = Vec::with_capacity(candles.len());
    for (&timestamp, &(close, volume_b)) in candles {
        while let Some(last) = filled.last()
            && last.timestamp + HOUR < timestamp
        {
            filled.push(PoolCandle {
                timestamp: last.timestamp + HOUR,
                close: last.close,
                volume_b: Decimal::ZERO,
            });
        }
        filled.push(PoolCandle {
            timestamp,
            close,
            volume_b,
        });
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn server(bodies: Vec<String>) -> String {
        answers(bodies.into_iter().map(|body| ("200 OK", body)).collect()).await
    }

    /// Answers one request per status and body, and returns the URL.
    async fn answers(answers: Vec<(&'static str, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 4096]).await.unwrap();
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        url
    }

    fn body(list: &str) -> String {
        format!(
            r#"{{"data": {{"attributes": {{"ohlcv_list": [{list}]}}}},
                "meta": {{"base": {{"symbol": "SOL", "address": "mint-a"}},
                          "quote": {{"symbol": "USDC", "address": "mint-b"}}}}}}"#
        )
    }

    #[tokio::test]
    async fn fills_hours_without_trades() {
        let list = "[14400, 1, 1, 1, 103.5, 30], [3600, 1, 1, 1, 101, 10], [0, 1, 1, 1, 99, 5]";
        let provider = GeckoTerminalProvider::new().with_base_url(server(vec![body(list)]).await);

        let history = provider
            .get_pool_history("pool", "mint-a", 3600, 20_000)
            .await
            .unwrap();

        assert_eq!(
            (history.symbol_a.as_str(), history.symbol_b.as_str()),
            ("SOL", "USDC")
        );
        let candles: Vec<_> = history
            .candles
            .iter()
            .map(|c| (c.timestamp, c.close, c.volume_b))
            .collect();
        assert_eq!(
            candles,
            [
                (3600, dec!(101), dec!(10)),
                (7200, dec!(101), dec!(0)),
                (10800, dec!(101), dec!(0)),
                (14400, dec!(103.5), dec!(30)),
            ]
        );
    }

    #[tokio::test]
    async fn asks_for_older_pages() {
        let newest = 2000 * HOUR;
        let page = |last: u64, count: u64| {
            let candles: Vec<_> = (0..count)
                .map(|i| format!("[{}, 1, 1, 1, 2, 3]", last - i * HOUR))
                .collect();
            body(&candles.join(","))
        };
        let url = server(vec![page(newest, 1000), page(newest - 1000 * HOUR, 5)]).await;

        let history = GeckoTerminalProvider::new()
            .with_base_url(url)
            .get_pool_history("pool", "mint-a", 0, newest)
            .await
            .unwrap();

        assert_eq!(history.candles.len(), 1005);
        assert_eq!(history.candles[1004].timestamp, newest);
    }

    #[tokio::test]
    async fn only_the_limit_of_the_history_shortens_it() {
        let candles: Vec<_> = (0..1000)
            .map(|i| format!("[{}, 1, 1, 1, 2, 3]", (2000 - i) * HOUR))
            .collect();
        let page = body(&candles.join(","));
        for (status, works) in [("401 Unauthorized", true), ("429 Too Many Requests", false)] {
            let pages = vec![("200 OK", page.clone()), (status, String::new())];
            let result = GeckoTerminalProvider::new()
                .with_base_url(answers(pages).await)
                .get_pool_history("pool", "mint-a", 0, 2000 * HOUR)
                .await;
            assert_eq!(result.is_ok(), works, "{status}");
        }
    }

    #[tokio::test]
    async fn rejects_the_price_of_another_token() {
        let url = server(vec![body("[3600, 1, 1, 1, 1, 1]")]).await;
        let result = GeckoTerminalProvider::new()
            .with_base_url(url)
            .get_pool_history("pool", "mint-b", 0, 7200)
            .await;
        assert!(result.is_err());
    }
}
