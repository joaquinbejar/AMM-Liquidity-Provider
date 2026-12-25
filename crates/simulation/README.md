# clmm-lp-simulation

Simulates a concentrated liquidity position over a list of prices, historical or random, with
different rebalancing strategies: static, periodic, threshold and impermanent loss limit.

```rust
use clmm_lp_domain::prelude::{Price, PriceRange};
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;

fn main() -> Result<(), SimulationError> {
    let price = |value: i64| Price::new(Decimal::from(value));
    let config = SimulationConfig::new(Decimal::from(1_000), PriceRange::new(price(90), price(110)));

    let outcome = simulate(
        &config,
        &[price(100), price(104), price(97), price(101)],
        &ConstantVolume(Decimal::from(50_000)),
        &ConstantLiquidity(Decimal::from(10_000)),
        &StaticRange,
    )?;
    println!("Net PnL: {}", outcome.summary.net_pnl);
    Ok(())
}
```

All the amounts are in token B, the quote token.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
