# clmm-lp-protocols

Reads pools and positions of Orca Whirlpools from Solana, with several RPC endpoints, and builds
the instructions to change them. It does not sign nor send anything by itself.

```rust,no_run
use clmm_lp_protocols::prelude::*;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let reader = WhirlpoolReader::new(Arc::new(RpcProvider::mainnet()));
    let pool = reader
        .get_pool_state("Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE")
        .await?;
    let (decimals_a, decimals_b) = reader.get_decimals(&pool).await?;
    println!("Price: {}", pool.price_with_decimals(decimals_a, decimals_b));
    Ok(())
}
```

Positions in bundles and tokens with transfer hooks are not supported.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
