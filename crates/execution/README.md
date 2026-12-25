# clmm-lp-execution

Follows positions of Orca Whirlpools, with their PnL and alerts, and changes them: open, increase,
decrease, collect, rebalance and close. Each change is saved before every transaction, so a restart
continues it instead of repeating it.

```rust,no_run
use clmm_lp_execution::prelude::*;
use clmm_lp_protocols::prelude::RpcProvider;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let monitor = PositionMonitor::new(Arc::new(RpcProvider::mainnet()), MonitorConfig::default());
    monitor.add_position("<POSITION_ADDRESS>").await?;
    for position in monitor.get_positions().await {
        println!("{} in range: {}", position.address, position.in_range);
    }
    Ok(())
}
```

> **Experimental.** Signing transactions has only been tested with a local validator and a copy of a
> real pool. Use a small wallet and small limits.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
