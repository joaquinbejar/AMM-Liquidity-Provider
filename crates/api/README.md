# clmm-lp-api

Server with a REST API and WebSockets to follow and change positions of Orca Whirlpools, and to run
automated strategies.

```bash
cargo install clmm-lp-api

# At least 16 characters. The server does not start without a key
export API_KEYS="$(openssl rand -hex 32):execute"
clmm-lp-api
```

The documentation of the endpoints is at <http://localhost:8080/docs>. All the settings are in
[.env.example](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/blob/main/.env.example).

It can also be part of another program:

```rust,no_run
use clmm_lp_api::server::{ApiServer, ServerConfig, shutdown_signal};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let server = ApiServer::connect(ServerConfig::from_env()?).await?;
    server.run_with_shutdown(shutdown_signal()).await?;
    Ok(())
}
```

> **Experimental.** By default it only simulates (`DRY_RUN=true`). Signing transactions has only been
> tested with a local validator and a copy of a real pool.

## Project

Part of [CLMM Liquidity Provider](https://github.com/joaquinbejar/CLMM-Liquidity-Provider), a set of
crates to analyze, simulate and manage liquidity on Orca Whirlpools.

License: MIT OR Apache-2.0
