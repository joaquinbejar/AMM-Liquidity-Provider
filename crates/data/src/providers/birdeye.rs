//! Birdeye API provider for market data.

use crate::MarketDataProvider;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use clmm_lp_domain::entities::price_candle::PriceCandle;
use clmm_lp_domain::entities::token::Token;
use clmm_lp_domain::value_objects::{amount::Amount, price::Price};
use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde::Deserialize;

#[derive(Deserialize, Debug)]
struct BirdeyeOhlcvResponse {
    data: BirdeyeData,
    success: bool,
}

#[derive(Deserialize, Debug)]
struct BirdeyeData {
    items: Vec<BirdeyeCandle>,
}

#[derive(Deserialize, Debug)]
struct BirdeyeCandle {
    o: f64,
    h: f64,
    l: f64,
    c: f64,
    /// Volume in units of the token, not in USD.
    v: f64,
    #[serde(rename = "unixTime")]
    unix_time: u64,
}

/// Provider for Birdeye API.
pub struct BirdeyeProvider {
    /// The HTTP client.
    pub client: Client,
    /// The API key.
    pub api_key: String,
}

impl BirdeyeProvider {
    /// Creates a new BirdeyeProvider.
    pub fn new(api_key: String) -> Self {
        Self {
            client: Client::new(),
            api_key,
        }
    }

    fn map_resolution(seconds: u64) -> Result<&'static str> {
        Ok(match seconds {
            60 => "1m",
            180 => "3m",
            300 => "5m",
            900 => "15m",
            1800 => "30m",
            3600 => "1H",
            7200 => "2H",
            14400 => "4H",
            43200 => "12H",
            86400 => "1D",
            _ => bail!("Birdeye has no candles of {seconds} seconds"),
        })
    }
}

#[async_trait]
impl MarketDataProvider for BirdeyeProvider {
    async fn get_price_history(
        &self,
        token_a: &Token,
        token_b: &Token,
        start_time: u64,
        end_time: u64,
        resolution: u64,
    ) -> Result<Vec<PriceCandle>> {
        // Birdeye only gives prices in USD
        if !token_b.symbol.to_uppercase().contains("USD") {
            bail!(
                "Birdeye has no {}/{} prices",
                token_a.symbol,
                token_b.symbol
            );
        }
        let resolution_str = Self::map_resolution(resolution)?;
        let url = format!(
            "https://public-api.birdeye.so/defi/ohlcv?address={}&type={}&time_from={}&time_to={}",
            token_a.mint_address, resolution_str, start_time, end_time
        );

        let resp = self
            .client
            .get(&url)
            .header("X-API-KEY", &self.api_key)
            .header("accept", "application/json")
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            return Err(anyhow::anyhow!("Birdeye API error: {} - {}", status, text));
        }

        let data: BirdeyeOhlcvResponse = resp.json().await?;

        if !data.success {
            return Err(anyhow::anyhow!("Birdeye API returned success=false"));
        }

        let candles = data
            .data
            .items
            .into_iter()
            .map(|item| {
                let decimal =
                    |value| Decimal::from_f64(value).context("Birdeye returned an invalid number");
                let volume = Amount::from_decimal(decimal(item.v)?, token_a.decimals)
                    .context("Birdeye returned an invalid volume")?;

                Ok(PriceCandle {
                    token_a: token_a.clone(),
                    token_b: token_b.clone(),
                    start_timestamp: item.unix_time,
                    duration_seconds: resolution,
                    open: Price::new(decimal(item.o)?),
                    high: Price::new(decimal(item.h)?),
                    low: Price::new(decimal(item.l)?),
                    close: Price::new(decimal(item.c)?),
                    volume_token_a: volume,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        Ok(candles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_resolution_is_an_error() {
        assert_eq!(BirdeyeProvider::map_resolution(3600).unwrap(), "1H");
        assert!(BirdeyeProvider::map_resolution(0).is_err());
        assert!(BirdeyeProvider::map_resolution(3601).is_err());
    }
}
