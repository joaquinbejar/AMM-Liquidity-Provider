# clmm-lp-domain

Math and types of concentrated liquidity: ticks and prices, token amounts of a range, fees and
impermanent loss. It does not use the network.

```rust
use clmm_lp_domain::prelude::*;
use rust_decimal::Decimal;

fn main() -> Result<(), &'static str> {
    let price = |value: i64| Decimal::from(value);

    // A position between 90 and 110, opened at 100, when the price falls to 95
    let loss = calculate_il_concentrated(price(100), price(95), price(90), price(110))?;
    assert!(loss < Decimal::ZERO);

    let tick = price_to_tick(price(100))?;
    assert!(tick_to_price(tick)? <= price(100));
    Ok(())
}
```

Impermanent loss is a fraction and never positive: -0.05 is a loss of 5%.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
