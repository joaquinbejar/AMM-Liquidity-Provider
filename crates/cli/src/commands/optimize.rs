//! Search of the best range and strategy for a pool.

use super::{CostArgs, load_market};
use crate::output::{OptimizationReport, RangeRow, StrategyRow, write_report};
use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use clmm_lp_data::prelude::PoolMarket;
use clmm_lp_domain::prelude::{Price, PriceRange};
use clmm_lp_optimization::prelude::*;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use std::path::PathBuf;

/// Arguments for the optimize command.
#[derive(Debug, Clone, clap::Args)]
pub struct OptimizeArgs {
    /// Address of the Orca pool
    #[arg(long)]
    pub pool: String,

    /// Days of history to measure the volatility and the volume
    #[arg(short, long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..))]
    pub days: u64,

    /// Days that the position will be open
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=365))]
    pub horizon: u64,

    /// Capital, in token B
    #[arg(long, default_value = "1000")]
    pub capital: Decimal,

    /// Optimization objective
    #[arg(long, value_enum, default_value_t = ObjectiveArg::Pnl)]
    pub objective: ObjectiveArg,

    /// Number of random price paths
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u64).range(1..=100_000))]
    pub iterations: u64,

    /// Seed of the random paths. The same seed gives the same result
    #[arg(long, default_value_t = 1)]
    pub seed: u64,

    /// Number of ranges and strategies to show
    #[arg(long, default_value_t = 5)]
    pub top: usize,

    /// Costs of the rebalances
    #[command(flatten)]
    pub costs: CostArgs,

    /// Also save the report to a file: .json, .csv, .html or .md
    #[arg(short, long)]
    pub output: Option<PathBuf>,
}

/// Optimization objective.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ObjectiveArg {
    /// Maximize net PnL
    Pnl,
    /// Maximize fees earned
    Fees,
    /// Maximize the Sharpe ratio
    Sharpe,
    /// Minimize impermanent loss
    MinIl,
    /// Maximize the time in range
    TimeInRange,
}

impl ObjectiveArg {
    fn build(self) -> Box<dyn ObjectiveFunction> {
        match self {
            Self::Pnl => Box::new(MaximizeNetPnL),
            Self::Fees => Box::new(MaximizeFees),
            Self::Sharpe => Box::new(MaximizeSharpeRatio::default()),
            Self::MinIl => Box::new(MinimizeIL::default()),
            Self::TimeInRange => Box::new(MaximizeTimeInRange),
        }
    }
}

/// Runs the optimize command.
pub async fn run_optimize(args: OptimizeArgs) -> Result<()> {
    let market = load_market(&args.pool, args.days * 24).await?;
    println!("Simulating {} price paths...", args.iterations);
    let report = optimize(&args, &market)?;
    write_report(&report, &report.document(), args.output.as_deref())
}

fn optimize(args: &OptimizeArgs, pool: &PoolMarket) -> Result<OptimizationReport> {
    let volatility = pool.volatility()?;
    let hourly_volume = pool.mean_volume();
    let objective = args.objective.build();

    let model = GeometricBrownianMotion {
        initial_price: pool.price,
        drift: 0.0,
        volatility,
        time_step: 1.0 / (365.0 * 24.0),
    };
    let steps = args.horizon as usize * 24;
    let market = Market {
        price: pool.price,
        paths: &MonteCarlo::new(&model, steps, args.iterations as usize, args.seed),
        volume: &ConstantVolume(hourly_volume),
        liquidity: &pool.liquidity,
    };
    // The optimizers set the range
    let any_range = PriceRange::new(Price::new(pool.price), Price::new(pool.price));
    let config = pool.config(args.capital, any_range, args.costs.into());

    let ranges = RangeOptimizer::default().optimize(&market, &config, &*objective)?;
    let Some(best) = ranges.first() else {
        bail!("No range meets the limits: the price moves too much for this horizon");
    };
    let strategies =
        ParameterOptimizer::default().optimize(&market, &config, best.width, &*objective)?;

    let mut assumptions = pool.assumptions(args.costs.into());
    assumptions.push(format!(
        "The price moves at random with the volatility of the last {} days, without trend. \
         The volume is always the mean of those days.",
        args.days
    ));

    Ok(OptimizationReport {
        pool: pool.pool.clone(),
        symbol_a: pool.symbol_a.clone(),
        symbol_b: pool.symbol_b.clone(),
        current_price: pool.price,
        volatility: Decimal::from_f64(volatility).context("Invalid volatility")?,
        hourly_volume,
        capital: args.capital,
        horizon_days: args.horizon,
        objective: objective.name().to_string(),
        ranges: ranges
            .iter()
            .take(args.top)
            .map(|c| RangeRow {
                width: c.width,
                lower: c.range.lower_price.value,
                upper: c.range.upper_price.value,
                fees: c.result.mean.total_fees_earned,
                impermanent_loss: c.result.mean.total_il,
                net_pnl: c.result.mean.net_pnl,
                worst_net_pnl: c.result.var_95_net_pnl,
                time_in_range: c.result.mean.time_in_range_percentage,
                sharpe_ratio: c.result.mean.sharpe_ratio(Decimal::ZERO),
            })
            .collect(),
        strategies: strategies
            .iter()
            .take(args.top)
            .map(|c| StrategyRow {
                strategy: c.strategy.to_string(),
                rebalances: c.result.mean_rebalances,
                cost: c.result.mean_rebalance_cost,
                fees: c.result.mean.total_fees_earned,
                net_pnl: c.result.mean.net_pnl,
                worst_net_pnl: c.result.var_95_net_pnl,
            })
            .collect(),
        assumptions,
    })
}
