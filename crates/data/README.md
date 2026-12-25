# clmm-lp-data

Market data and storage for concentrated liquidity positions:

- **Providers**: GeckoTerminal (hourly history of a pool), Orca (statistics of the pools), Jupiter
  (current prices), Birdeye and CSV files. Birdeye has not been tested with a real key
- **Cache**: in memory and in files
- **PostgreSQL**: strategies, operations, PnL history, pool liquidity, simulations and prices. The crate includes its migrations

```rust,no_run
use clmm_lp_data::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let end = 1_790_000_000;
    let start = end - 24 * HOUR;
    let history = GeckoTerminalProvider::new()
        .get_pool_history(
            "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
            "So11111111111111111111111111111111111111112",
            start,
            end,
        )
        .await?;
    println!("{} hours of {}/{}", history.candles.len(), history.symbol_a, history.symbol_b);

    let database = Database::connect("postgres://user:password@localhost/clmm_lp").await?;
    database.migrate().await?;
    Ok(())
}
```

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
