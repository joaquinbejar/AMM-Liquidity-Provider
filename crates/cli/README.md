# clmm-lp-cli

Analyzes Orca pools, and tests liquidity positions with their real history. It never signs
transactions.

```bash
cargo install clmm-lp-cli

# Price, volume and volatility of a pool
clmm-lp-cli analyze --pool <POOL_ADDRESS> --days 30

# Backtest a strategy
clmm-lp-cli backtest --pool <POOL_ADDRESS> --lower 50 --upper 70 --strategy periodic

# Find the best range and strategy
clmm-lp-cli optimize --pool <POOL_ADDRESS> --objective sharpe
```

`--output` saves the report as `.json`, `.csv`, `.html` or `.md`. `SOLANA_RPC_URL` changes the RPC
endpoint. The commands of `db` need `DATABASE_URL`, with PostgreSQL.

There is no public history of the liquidity of the pools, so simulations assume the current one. With
`DATABASE_URL`, `backtest` uses the one that the server `clmm-lp-api` records every hour.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
