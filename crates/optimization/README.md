# clmm-lp-optimization

Compares price ranges and rebalancing strategies over the same random price paths, and sorts them
by an objective: PnL, fees, Sharpe ratio, impermanent loss or time in range.

```rust
use clmm_lp_domain::prelude::{Price, PriceRange};
use clmm_lp_optimization::prelude::*;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;

fn main() -> Result<(), SimulationError> {
    let price = Decimal::from(100);
    let model = GeometricBrownianMotion {
        initial_price: price,
        drift: 0.0,
        volatility: 0.5,
        time_step: 1.0 / 365.0,
    };
    // 30 days, 40 paths, and the seed 1
    let paths = MonteCarlo::new(&model, 30, 40, 1);
    let market = Market {
        price,
        paths: &paths,
        volume: &ConstantVolume(Decimal::from(10_000)),
        liquidity: &ConstantLiquidity(Decimal::from(10_000)),
    };
    // The optimizer replaces this range with the ones that it tries
    let range = PriceRange::new(Price::new(Decimal::from(90)), Price::new(Decimal::from(110)));
    let config = SimulationConfig::new(Decimal::from(1_000), range).with_step_duration(86_400);

    for candidate in RangeOptimizer::default().optimize(&market, &config, &MaximizeNetPnL)? {
        println!("width {}: score {}", candidate.width, candidate.score);
    }
    Ok(())
}
```

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
