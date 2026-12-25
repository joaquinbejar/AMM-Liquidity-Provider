//! Backtest of a strategy over the real history of a pool.

use super::{CostArgs, load_market};
use crate::output::{BacktestReport, write_report};
use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use clmm_lp_data::prelude::{Database, PoolMarket};
use clmm_lp_domain::prelude::{Price, PriceRange};
use clmm_lp_optimization::prelude::StrategyChoice;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use std::path::PathBuf;

/// Arguments for the backtest command.
#[derive(Debug, Clone, clap::Args)]
pub struct BacktestArgs {
    /// Address of the Orca pool
    #[arg(long)]
    pub pool: String,

    /// Days of history to backtest
    #[arg(short, long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..))]
    pub days: u64,

    /// Lower price bound, in token B
    #[arg(long)]
    pub lower: Decimal,

    /// Upper price bound, in token B
    #[arg(long)]
    pub upper: Decimal,

    /// Initial capital, in token B
    #[arg(long, default_value = "1000")]
    pub capital: Decimal,

    /// Rebalancing strategy
    #[arg(long, value_enum, default_value_t = StrategyArg::Static)]
    pub strategy: StrategyArg,

    /// Hours between rebalances (periodic strategy)
    #[arg(long, default_value_t = 24)]
    pub rebalance_interval: u64,

    /// Distance to the center of the range (threshold strategy, 0.05 is 5%)
    #[arg(long, default_value = "0.05")]
    pub threshold_pct: Decimal,

    /// Impermanent loss that causes a rebalance (il-limit strategy, 0.05 is 5%)
    #[arg(long, default_value = "0.05")]
    pub max_il: Decimal,

    /// Costs of the rebalances
    #[command(flatten)]
    pub costs: CostArgs,

    /// Also save the report to a file: .json, .csv, .html or .md
    #[arg(short, long)]
    pub output: Option<PathBuf>,
}

/// Rebalancing strategy for a backtest.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum StrategyArg {
    /// Never rebalance
    Static,
    /// Rebalance at fixed intervals
    Periodic,
    /// Rebalance out of range or far from its center
    Threshold,
    /// Rebalance out of range or with too much impermanent loss
    IlLimit,
}

impl BacktestArgs {
    fn strategy(&self) -> StrategyChoice {
        match self.strategy {
            StrategyArg::Static => StrategyChoice::Static,
            StrategyArg::Periodic => StrategyChoice::Periodic {
                interval: self.rebalance_interval,
            },
            StrategyArg::Threshold => StrategyChoice::Threshold {
                threshold: self.threshold_pct,
            },
            StrategyArg::IlLimit => StrategyChoice::ILLimit {
                max_il: self.max_il,
            },
        }
    }
}

/// Runs the backtest command.
pub async fn run_backtest(args: BacktestArgs) -> Result<()> {
    if args.lower <= Decimal::ZERO || args.lower >= args.upper {
        bail!("--lower must be positive and less than --upper");
    }
    let mut market = load_market(&args.pool, args.days * 24).await?;
    if let Ok(url) = std::env::var("DATABASE_URL")
        && let Err(e) = load_liquidity(&mut market, &url).await
    {
        eprintln!("⚠️  Using the current liquidity: {e:#}");
    }
    let report = backtest(&args, &market)?;
    write_report(&report, &report.document(), args.output.as_deref())
}

/// Reads the liquidity that the API server recorded in its database.
async fn load_liquidity(market: &mut PoolMarket, database_url: &str) -> Result<()> {
    let database = Database::connect(database_url)
        .await
        .context("Cannot connect to the database")?;
    market.load_liquidity(&database).await
}

fn backtest(args: &BacktestArgs, market: &PoolMarket) -> Result<BacktestReport> {
    let range = PriceRange::new(Price::new(args.lower), Price::new(args.upper));
    let width = (args.upper - args.lower) / ((args.upper + args.lower) / Decimal::TWO);
    let strategy = args.strategy();

    let summary = simulate(
        &market.config(args.capital, range, args.costs.into()),
        &market.prices(),
        &market.volume(),
        &market.hourly_liquidity(),
        &*strategy.build(width),
    )?
    .summary;

    Ok(BacktestReport {
        pool: market.pool.clone(),
        symbol_a: market.symbol_a.clone(),
        symbol_b: market.symbol_b.clone(),
        hours: summary.total_steps,
        entry_price: summary.entry_price.value,
        final_price: summary.final_price.value,
        range_lower: args.lower,
        range_upper: args.upper,
        strategy: strategy.to_string(),
        initial_capital: summary.initial_capital,
        final_value: summary.final_value,
        net_pnl: summary.net_pnl,
        net_return: summary.per_capital(summary.net_pnl),
        fees: summary.total_fees,
        impermanent_loss: summary.total_il,
        hodl_value: summary.hodl_value,
        vs_hodl: summary.vs_hodl,
        time_in_range: summary.time_in_range_pct(),
        max_drawdown: summary.max_drawdown_pct,
        rebalances: summary.rebalance_count,
        rebalance_cost: summary.total_rebalance_cost,
        sharpe_ratio: summary.to_result().sharpe_ratio(Decimal::ZERO),
        assumptions: market.assumptions(args.costs.into()),
    })
}
