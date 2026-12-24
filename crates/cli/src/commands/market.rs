//! Commands that show the market of a pool.

use super::load_market;
use crate::output::{Document, Section, write_report};
use anyhow::{Context, Result};
use clap::Args;
use clmm_lp_data::prelude::PoolMarket;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde::Serialize;
use std::path::PathBuf;

/// Arguments of the market data command.
#[derive(Debug, Clone, Args)]
pub struct MarketDataArgs {
    /// Address of an Orca pool
    #[arg(short, long)]
    pub pool: String,

    /// Hours of history to fetch
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u64).range(2..=8760))]
    pub hours: u64,

    /// Also save the data to a file: .json, .csv, .html or .md
    #[arg(short, long)]
    pub output: Option<PathBuf>,
}

/// Arguments of the analyze command.
#[derive(Debug, Clone, Args)]
pub struct AnalyzeArgs {
    /// Address of an Orca pool
    #[arg(short, long)]
    pub pool: String,

    /// Days of history to analyze
    #[arg(short, long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=365))]
    pub days: u64,

    /// Also save the analysis to a file: .json, .csv, .html or .md
    #[arg(short, long)]
    pub output: Option<PathBuf>,
}

#[derive(Serialize)]
struct Hour {
    time: String,
    close: Decimal,
    volume: Decimal,
}

/// Runs the market data command.
pub async fn run_market_data(args: MarketDataArgs) -> Result<()> {
    let market = load_market(&args.pool, args.hours).await?;
    let hours: Vec<Hour> = market
        .candles
        .iter()
        .map(|c| Hour {
            time: i64::try_from(c.timestamp)
                .ok()
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .unwrap_or_default()
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            close: c.close,
            volume: c.volume_b,
        })
        .collect();

    let mut rows = vec![vec![
        "Time (UTC)".to_string(),
        "Close".to_string(),
        format!("Volume ({})", market.symbol_b),
    ]];
    rows.extend(hours.iter().map(|h| {
        vec![
            h.time.clone(),
            h.close.round_dp(6).to_string(),
            h.volume.round_dp(2).to_string(),
        ]
    }));
    let document = Document {
        title: format!("{}/{}, by hour", market.symbol_a, market.symbol_b),
        sections: vec![Section {
            title: "Price and volume".to_string(),
            rows,
        }],
        notes: vec!["Source: GeckoTerminal. Only the trades of this pool.".to_string()],
    };
    write_report(&hours, &document, args.output.as_deref())
}

/// Statistics of a pool in a period. Fractions, not percentages.
#[derive(Debug, Serialize)]
struct Analysis {
    pool: String,
    symbol_a: String,
    symbol_b: String,
    hours: usize,
    current_price: Decimal,
    change: Decimal,
    high: Decimal,
    low: Decimal,
    mean_price: Decimal,
    annual_volatility: Decimal,
    daily_volatility: Decimal,
    daily_volume: Decimal,
    fee_rate: Decimal,
}

impl Analysis {
    fn new(market: &PoolMarket) -> Result<Self> {
        let closes = || market.candles.iter().map(|c| c.close);
        let first = closes().next().context("No prices")?;
        let last = closes().next_back().context("No prices")?;
        let volatility = market.volatility()?;
        let decimal = |value| Decimal::from_f64(value).context("Invalid volatility");

        Ok(Self {
            pool: market.pool.clone(),
            symbol_a: market.symbol_a.clone(),
            symbol_b: market.symbol_b.clone(),
            hours: market.candles.len(),
            current_price: market.price,
            change: (last - first).checked_div(first).context("Invalid price")?,
            high: closes().max().context("No prices")?,
            low: closes().min().context("No prices")?,
            mean_price: closes().sum::<Decimal>() / Decimal::from(market.candles.len()),
            annual_volatility: decimal(volatility)?,
            daily_volatility: decimal(volatility / 365.0_f64.sqrt())?,
            daily_volume: market.mean_volume() * Decimal::from(24),
            fee_rate: market.fee_rate.as_decimal(),
        })
    }

    fn document(&self) -> Document {
        let price = |value: Decimal| value.round_sf(6).unwrap_or(value).normalize().to_string();
        let percent = |value: Decimal| format!("{:.2}%", value * Decimal::ONE_HUNDRED);
        // After a week, a random price is this far or less two times out of three
        let week = self.daily_volatility * Decimal::new(26458, 4);
        let range = |moves: Decimal| {
            let half = self.current_price * week * moves;
            let low = (self.current_price - half).max(Decimal::ZERO);
            format!("{} to {}", price(low), price(self.current_price + half))
        };

        Document {
            title: format!("{}/{}", self.symbol_a, self.symbol_b),
            sections: vec![
                Section::values(
                    &format!("Price in {}", self.symbol_b),
                    [
                        ("Current", price(self.current_price)),
                        ("Change", percent(self.change)),
                        ("High", price(self.high)),
                        ("Low", price(self.low)),
                        ("Mean", price(self.mean_price)),
                    ],
                ),
                Section::values(
                    "Activity",
                    [
                        ("Annual volatility", percent(self.annual_volatility)),
                        ("Daily volatility", percent(self.daily_volatility)),
                        (
                            "Mean daily volume",
                            format!("{:.0} {}", self.daily_volume, self.symbol_b),
                        ),
                        (
                            "Pool fee",
                            format!("{}%", (self.fee_rate * Decimal::ONE_HUNDRED).normalize()),
                        ),
                    ],
                ),
                Section::values(
                    "Moves of a week",
                    [
                        ("1 deviation", range(Decimal::ONE)),
                        ("2 deviations", range(Decimal::TWO)),
                    ],
                ),
            ],
            notes: vec![
                format!("Based on the last {} hours of this pool.", self.hours),
                "The moves take a price without trend. They are not advice: compare ranges with \
                 the optimize and backtest commands."
                    .to_string(),
            ],
        }
    }
}

/// Runs the analyze command.
pub async fn run_analyze(args: AnalyzeArgs) -> Result<()> {
    let analysis = Analysis::new(&load_market(&args.pool, args.days * 24).await?)?;
    write_report(&analysis, &analysis.document(), args.output.as_deref())
}
