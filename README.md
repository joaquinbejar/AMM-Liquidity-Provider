[![Dual License](https://img.shields.io/badge/license-MIT-blue)](./LICENSE)
[![Stars](https://img.shields.io/github/stars/joaquinbejar/CLMM-Liquidity-Provider.svg)](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/stargazers)
[![Issues](https://img.shields.io/github/issues/joaquinbejar/CLMM-Liquidity-Provider.svg)](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/issues)
[![PRs](https://img.shields.io/github/issues-pr/joaquinbejar/CLMM-Liquidity-Provider.svg)](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/pulls)
[![Build Status](https://img.shields.io/github/actions/workflow/status/joaquinbejar/CLMM-Liquidity-Provider/build.yml)](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/actions)
[![Coverage](https://img.shields.io/codecov/c/github/joaquinbejar/CLMM-Liquidity-Provider)](https://codecov.io/gh/joaquinbejar/CLMM-Liquidity-Provider)
[![Rust Version](https://img.shields.io/badge/rust-1.100.1-orange.svg)](https://www.rust-lang.org/)
[![Docker](https://img.shields.io/badge/docker-ready-blue.svg)](https://github.com/joaquinbejar/CLMM-Liquidity-Provider/pkgs/container/clmm-liquidity-provider%2Fapi)

### Crates

| Crate | Version | Docs |
|-------|---------|------|
| `clmm-lp-domain` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-domain.svg)](https://crates.io/crates/clmm-lp-domain) | [![Docs](https://docs.rs/clmm-lp-domain/badge.svg)](https://docs.rs/clmm-lp-domain) |
| `clmm-lp-simulation` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-simulation.svg)](https://crates.io/crates/clmm-lp-simulation) | [![Docs](https://docs.rs/clmm-lp-simulation/badge.svg)](https://docs.rs/clmm-lp-simulation) |
| `clmm-lp-optimization` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-optimization.svg)](https://crates.io/crates/clmm-lp-optimization) | [![Docs](https://docs.rs/clmm-lp-optimization/badge.svg)](https://docs.rs/clmm-lp-optimization) |
| `clmm-lp-protocols` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-protocols.svg)](https://crates.io/crates/clmm-lp-protocols) | [![Docs](https://docs.rs/clmm-lp-protocols/badge.svg)](https://docs.rs/clmm-lp-protocols) |
| `clmm-lp-execution` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-execution.svg)](https://crates.io/crates/clmm-lp-execution) | [![Docs](https://docs.rs/clmm-lp-execution/badge.svg)](https://docs.rs/clmm-lp-execution) |
| `clmm-lp-data` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-data.svg)](https://crates.io/crates/clmm-lp-data) | [![Docs](https://docs.rs/clmm-lp-data/badge.svg)](https://docs.rs/clmm-lp-data) |
| `clmm-lp-cli` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-cli.svg)](https://crates.io/crates/clmm-lp-cli) | [![Docs](https://docs.rs/clmm-lp-cli/badge.svg)](https://docs.rs/clmm-lp-cli) |
| `clmm-lp-api` | [![Crates.io](https://img.shields.io/crates/v/clmm-lp-api.svg)](https://crates.io/crates/clmm-lp-api) | [![Docs](https://docs.rs/clmm-lp-api/badge.svg)](https://docs.rs/clmm-lp-api) |

<div style="text-align: center;">
<img src="https://raw.githubusercontent.com/joaquinbejar/CLMM-Liquidity-Provider/main/doc/images/logo.png" alt="CLMM Liquidity Provider" style="width: 100%; height: 100%;">
</div>

# CLMM Liquidity Provider Strategy Optimizer - Solana

A strategy analysis and optimization engine for liquidity providers on Solana Concentrated Liquidity Market Makers (CLMMs), targeting **Orca Whirlpools**.

> **⚠️ Experimental.** With `DRY_RUN=false` the API signs real transactions. That has only been tested with a local validator and a copy of a real pool: try it first in devnet, or with a small wallet and small limits. By default everything is a dry run.

Built for market makers and sophisticated LPs who need to:
- Analyze pools and calculate impermanent loss (IL) in real-time
- Simulate positions over historical data with multiple rebalancing strategies
- Open, change, rebalance and close positions, by hand or with automated strategies
- Monitor positions with real-time alerts and notifications
- Access everything via CLI, REST API, or Web Dashboard

## 🚀 Value Proposition

DeFi market making requires more than just chasing high APY. This project solves three critical problems:
1.  **Risk Quantification**: Precise calculation of impermanent loss risks before entering positions.
2.  **Range Optimization**: Finding the mathematical optimal tick ranges to maximize fee capture while minimizing IL.
3.  **Scenario Simulation**: Stress-testing positions against historical and Monte Carlo simulated market conditions.

---

## 🏗 Architecture

The project follows a **Domain-Driven Design (DDD)** approach, separated into modular crates within a cargo workspace.

```mermaid
graph TD
    subgraph "User Interfaces"
        User[User]
        Browser[Web Browser]
    end
    
    User --> CLI[CLI Crate]
    User --> API[API Crate]
    Browser --> Dashboard[Web Dashboard]
    Dashboard --> API
    
    subgraph "Application Layer"
        CLI --> Optimization[Optimization Crate]
        CLI --> Simulation[Simulation Crate]
        API --> Execution[Execution Crate]
        API --> Protocols[Protocols Crate]
    end
    
    subgraph "Core Domain"
        Optimization --> Domain[Domain Crate]
        Simulation --> Domain
        Execution --> Domain
        Protocols --> Domain
    end
    
    subgraph "Infrastructure"
        Simulation --> Data[Data Crate]
        Execution --> Protocols
        Protocols --> Data
        Data --> DB[(PostgreSQL)]
    end
    
    subgraph "External Services"
        Protocols -.-> |RPC| Solana[Solana Blockchain]
        Data -.-> |HTTP| Birdeye[Birdeye API]
        Data -.-> |HTTP| Jupiter[Jupiter API]
        API -.-> |WebSocket| Clients[WS Clients]
    end
```

### Module Overview

| Crate | Description |
|-------|-------------|
| **`clmm-lp-domain`** | Core entities, value objects, CLMM math, tick calculations, and IL formulas |
| **`clmm-lp-simulation`** | Backtesting engine, price path generators, rebalancing strategies |
| **`clmm-lp-optimization`** | Search of the best range and strategy with Monte Carlo, objective functions (PnL, Sharpe, IL) |
| **`clmm-lp-protocols`** | Solana protocol adapters (Orca Whirlpools), RPC provider with failover |
| **`clmm-lp-execution`** | Live monitoring, PnL tracking, alerts, wallet management, strategy execution |
| **`clmm-lp-data`** | Data providers (GeckoTerminal, Birdeye, Jupiter), caching, PostgreSQL repositories |
| **`clmm-lp-cli`** | CLI with market-data, analyze, backtest, optimize and db commands |
| **`clmm-lp-api`** | REST API with Swagger UI, JWT auth, WebSocket support |

### Web Dashboard

| Component | Description |
|-----------|-------------|
| **Dashboard** | Portfolio overview with charts and metrics |
| **Positions** | Position management with real-time updates |
| **Strategies** | Strategy configuration and control |
| **Pools** | Pool explorer with TVL, volume, APY |
| **Settings** | Configuration and preferences |

---

## 🛠 Tech Stack

### Backend (Rust)

| Category | Technology |
|----------|------------|
| **Language** | Rust 1.100.1 (Edition 2024) |
| **Async Runtime** | Tokio |
| **Web Framework** | Axum |
| **Database** | PostgreSQL (SQLx) |
| **Blockchain** | `solana-sdk`, `solana-client` |
| **Math** | `rust_decimal`, fixed-point precision |
| **Serialization** | Serde, JSON |
| **Logging** | `tracing` with structured logs |
| **Testing** | `proptest` for property-based testing |
| **API Docs** | `utoipa` (OpenAPI/Swagger) |

### Frontend (TypeScript)

| Category | Technology |
|----------|------------|
| **Framework** | React 19 |
| **Build Tool** | Vite |
| **Styling** | TailwindCSS |
| **State Management** | React Query (TanStack) |
| **Routing** | React Router |
| **Icons** | Lucide React |

---

## 📅 Roadmap & Status

The project is being built in incremental phases. **Current version: 0.4.0**

| Phase | Name | Status | Notes |
|-------|------|--------|-------|
| 0 | Foundation | ✅ Complete |  |
| 1 | Core Domain Models | ✅ Complete |  |
| 2 | Simulation Engine | ✅ Complete | The API records the pool liquidity: without records, it assumes the current one |
| 3 | Data Integration | ✅ Complete | Jupiter only has current prices, not history |
| 4 | Optimization Engine | ✅ Complete |  |
| 5 | CLI & Reporting | ✅ Complete |  |
| 6 | Database & Persistence | ✅ Complete | Strategies with their decisions, PnL history and pool liquidity, in PostgreSQL |
| 7 | Blockchain Integration | ✅ Complete | Without positions in bundles, nor tokens with transfer hooks |
| 8 | Live Monitoring | ✅ Complete | Without a database, the PnL start is lost on restart |
| 9 | Transaction Execution | 🚧 Beta | Tested with a local validator, not with real funds |
| 10 | Strategy Automation | 🚧 Beta | The same as 9 |
| 11 | REST API | ✅ Complete |  |
| 12 | Web Dashboard | ✅ Complete |  |
| 13 | Production Hardening | 🚧 Partial | In progress |
| 14 | Advanced Features | 📋 Planned |  |


---

## ✨ Features

### Core Capabilities

- **CLMM Mathematics**: Full implementation of concentrated liquidity math (tick ↔ price, sqrt_price, liquidity calculations)
- **Impermanent Loss**: Precise IL calculation for concentrated positions with range boundaries
- **Backtesting**: Simulate LP positions against the real price, volume, fee and liquidity of a pool, with multiple rebalancing strategies
- **Optimization**: Compare ranges and strategies over the same random price paths, with configurable objective functions
- **Protocol**: Orca Whirlpools

### Rebalancing Strategies

| Strategy | Description |
|----------|-------------|
| **Static** | Hold position without rebalancing |
| **Periodic** | Rebalance at fixed time intervals |
| **Threshold** | Rebalance when price moves beyond threshold |
| **IL Limit** | Rebalance when impermanent loss exceeds limit |

### Optimization Objectives

- **Maximize Net PnL** - Total return after fees and IL
- **Maximize Fee Earnings** - Focus on fee capture
- **Maximize Sharpe Ratio** - Risk-adjusted returns
- **Minimize IL** - Conservative IL minimization
- **Maximize Time in Range** - Optimize for range efficiency

### Live Monitoring

- **Wallet Tracking**: Set `TRACKED_WALLETS` and the API follows every Whirlpool position of those wallets (not the ones inside bundles)
- **PnL Calculation**: Value, fees, rewards of the pool and IL in USD, with the real token amounts. PnL counts since tracking started, or since the last liquidity change, because the chain does not store the entry price
- **PnL History**: What each position made is kept when it is closed, rebalanced or changed, and the cost of the operations is subtracted
- **Alerts**: Range exit and entry, IL and pending fees, by Telegram, Discord or webhook

### Execution

- **Operations**: Open, increase, decrease, collect, rebalance and close. Each one is saved in PostgreSQL before every transaction, so a restart continues it instead of repeating it
- **Limits**: Value of each operation, slippage and priority fee, set in the server
- **Stop-loss**: A strategy can have a maximum loss in USD. It counts across rebalances, closes every position and stops the strategy
- **Decisions**: What each strategy decided and why, also in dry run
- **Simulation**: Every transaction is simulated before it is signed. In dry run, that is all

### REST API

- **OpenAPI/Swagger**: Full API documentation at `/docs`
- **Authentication**: Required by default, with API keys (`X-API-Key`) or signed JWTs
- **Roles**: `read_only`, `execute` and `admin`, each one including the previous
- **WebSocket**: Real-time position updates and alerts

### Web Dashboard

- **Portfolio Overview**: Total value, PnL, fees, impermanent loss
- **Position Management**: Open, add and remove liquidity, rebalance, collect fees, close
- **Operations**: What was done, with its transactions and errors
- **Strategy Control**: Create, configure, start/stop automated strategies
- **Pool Explorer**: Browse pools with TVL, volume, and APY metrics
- **Real-time Updates**: WebSocket integration for live data

---

## ⚡️ Quick Start

### Prerequisites

- **Rust**: 1.100.1 (edition 2024). `rustup` installs it from `rust-toolchain.toml`
- **Node.js**: 22.22+ (for web dashboard)
- **Make**: Build automation
- **Docker**: Optional, for PostgreSQL
- **PostgreSQL**: 14+ (optional, for persistence)

### Installation

```bash
# Clone the repository
git clone https://github.com/joaquinbejar/CLMM-Liquidity-Provider.git
cd CLMM-Liquidity-Provider

# Build the project
make build

# Run tests
make test

# Install CLI globally (optional)
cargo install --path crates/cli
```

### Common Commands

The project includes a comprehensive `Makefile` for common tasks:

```bash
# Build the project
make build

# Run all tests (Unit & Integration)
make test

# Format code
make fmt

# Run Clippy lints
make lint

# Fix linting issues automatically
make lint-fix

# Pre-push checks (format + lint + test)
make pre-push

# Generate Documentation
make doc-open
```

### Running the API Server

```bash
# Start the API server (default port 8080)
cargo run --bin clmm-lp-api

# Or with environment variables
RUST_LOG=info API_PORT=8080 cargo run --bin clmm-lp-api
```

The API will be available at:
- **REST API**: `http://localhost:8080/api/v1`
- **Swagger UI**: `http://localhost:8080/docs`
- **WebSocket**: `ws://localhost:8080/api/v1/ws/positions` and `/api/v1/ws/alerts`

### Running the Web Dashboard

```bash
# Navigate to web directory
cd web

# Install dependencies
npm install

# Start development server
npm run dev
```

The dashboard will be available at `http://localhost:3000`.

> **Note**: The web dashboard requires the API server to be running on port 8080.

### CLI Usage

```bash
# Price, volume and volatility of an Orca pool
clmm-lp-cli analyze --pool <POOL_ADDRESS> --days 30
clmm-lp-cli market-data --pool <POOL_ADDRESS> --hours 24

# Backtest a strategy over the last 30 days of an Orca pool
clmm-lp-cli backtest --pool <POOL_ADDRESS> \
  --capital 10000 --lower 50 --upper 70 \
  --strategy periodic --rebalance-interval 24

# Find the best range and strategy for a pool
clmm-lp-cli optimize --pool <POOL_ADDRESS> \
  --capital 10000 --objective sharpe
```

### Output Formats

The CLI supports multiple output formats:

- **Table**: Rich formatted tables (default)
- **JSON**: Machine-readable JSON output
- **CSV**: Spreadsheet-compatible export
- **HTML**: Web-ready reports
- **Markdown**: Documentation-friendly format

---

## 📂 Project Structure

```text
CLMM-Liquidity-Provider/
├── Cargo.toml              # Workspace configuration
├── Makefile                # Task runner
├── .env.example            # Environment variables template
├── crates/
│   ├── api/                # REST API (Axum)
│   │   ├── handlers/       # Request handlers
│   │   ├── models.rs       # API request/response models
│   │   ├── auth.rs         # JWT & API key authentication
│   │   ├── store.rs        # Strategies, in PostgreSQL or in memory
│   │   ├── supervisor.rs   # Runs the strategies in only one replica
│   │   ├── openapi.rs      # Swagger/OpenAPI documentation
│   │   └── websocket.rs    # WebSocket handlers
│   ├── cli/                # CLI application
│   │   ├── commands/       # market-data, analyze, backtest, optimize
│   │   └── output/         # Reports and their formats
│   ├── data/               # Data layer
│   │   ├── providers/      # GeckoTerminal, Birdeye, Jupiter API clients
│   │   ├── repositories/   # PostgreSQL repositories
│   │   ├── cache/          # In-memory and file caching
│   │   └── migrations/     # SQL migration files
│   ├── domain/             # Core business logic
│   │   ├── entities/       # Pool, Position, Token
│   │   ├── metrics/        # IL, fees, PnL calculations
│   │   └── math/           # Tick math, liquidity, sqrt_price
│   ├── execution/          # Live execution engine
│   │   ├── alerts/         # Alert rules and notifiers
│   │   ├── monitor/        # Position monitor, PnL tracker
│   │   ├── operations/     # Changes of positions, that survive a restart
│   │   ├── strategy/       # Decision engine, executor
│   │   ├── transaction/    # Simulates, signs and confirms
│   │   └── wallet/         # Wallet management
│   ├── optimization/       # Strategy optimization
│   │   ├── range_optimizer.rs     # Best range
│   │   ├── parameter_optimizer.rs # Best rebalancing strategy
│   │   └── objective.rs           # Objective functions
│   ├── protocols/          # Blockchain adapters
│   │   ├── orca/           # Whirlpool reader and instructions
│   │   ├── rpc/            # RPC provider with failover
│   │   └── events/         # Event fetcher and parser
│   └── simulation/         # Backtesting engine
│       ├── engine.rs       # Single engine for backtest and optimization
│       ├── monte_carlo.rs  # Random price paths
│       └── strategies/     # Static, Periodic, Threshold, IL Limit
├── web/                    # Web Dashboard (React)
│   ├── src/
│   │   ├── components/     # UI components
│   │   ├── pages/          # Page components
│   │   ├── lib/            # API client, utilities
│   │   └── hooks/          # React hooks
│   ├── package.json
│   └── vite.config.ts
├── Docker/                 # Docker deployment
│   ├── docker-compose.yml  # Docker Swarm configuration
│   ├── api.Dockerfile      # API server image
│   ├── cli.Dockerfile      # CLI tool image
│   ├── web.Dockerfile      # Web dashboard image
│   ├── nginx.conf          # Nginx reverse proxy
│   └── monitoring/         # Prometheus, Grafana, AlertManager
├── tests/
│   └── load/k6/            # Load testing scripts
└── doc/images/             # Logo
```

## 🧪 Testing Strategy

We employ a rigorous testing strategy to ensure financial safety:

1. **Unit Tests**: For all mathematical formulas (Tick Math, IL)
2. **Property-Based Tests**: To verify invariants (e.g., "Liquidity can never be negative")
3. **Integration Tests**: Mocked RPC calls to verify protocol adapters
4. **Simulation Tests**: Monte Carlo runs to stress-test strategies
5. **End-to-End Tests**: Full workflow testing with test fixtures

```bash
# Run all tests
make test

# Run with coverage
make coverage

# Run specific crate tests
cargo test -p clmm-lp-domain
cargo test -p clmm-lp-simulation
```

---

## 🔧 Configuration

### Environment Variables

Create a `.env` file based on `.env.example`:

```bash
# Solana RPC
SOLANA_RPC_URL=https://api.mainnet-beta.solana.com
# Optional, comma-separated and of the same network
SOLANA_RPC_BACKUP_URLS=

# Database. Without it, strategies are lost on restart
DATABASE_URL=postgres://user:pass@localhost:5432/clmm_lp

# API Configuration
API_HOST=127.0.0.1
API_PORT=8080
# Required: the server does not start without API_KEYS or JWT_SECRET
# Generate keys with: openssl rand -hex 32
API_KEYS=<key>:execute

# With DRY_RUN=false, the API signs transactions with this wallet
DRY_RUN=true
WALLET_PATH=
MAX_OPERATION_USD=100
MAX_SLIPPAGE_BPS=100

# Wallet tracking (addresses only, never private keys)
TRACKED_WALLETS=

# Logging
RUST_LOG=info,clmm_lp=debug
```

### Strategy Configuration

Create a strategy in the dashboard, or with `POST /api/v1/strategies`:

```json
{
  "name": "SOL-USDC Rebalancer",
  "strategy_type": "threshold",
  "pool_address": "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE",
  "parameters": {
    "range_width_pct": "10",
    "rebalance_threshold_pct": "4",
    "max_il_pct": "8",
    "max_loss_usd": "50",
    "min_rebalance_interval_hours": 4
  },
  "auto_execute": false,
  "dry_run": true
}
```

- **Types**: `static_range`, `periodic`, `threshold` and `il_limit`, the same ones of the simulations
- **`range_width_pct`**: total width of the new ranges. 10 is 5% to each side of the price
- **`max_il_pct`**: closes the position with more impermanent loss than this. It starts again after each rebalance
- **`max_loss_usd`**: closes every position and stops the strategy after losing this much since it was started, with the realized PnL and the costs. It is checked at each evaluation (`eval_interval_secs`), so the final loss can be larger. What the tokens lose while they are in the wallet, between closing a position and opening the next one, does not count
- **`min_fees_to_collect_usd`**: collects the fees and rewards over this value. Default: 10
- **`auto_execute`**: without it, decisions are only logged. With it, and without any dry run, they are signed and sent

A strategy manages every tracked position of its pool, and only one can run in each pool.

---

## 🔒 Security Considerations

- **Dry Run Mode**: On by default (`DRY_RUN`), and it always wins over the setting of each strategy
- **Authentication**: Only the health probes and the API documentation (`/docs`) are public. Changing anything requires the `execute` role
- **CORS**: Closed by default. List allowed origins in `API_CORS_ORIGINS`
- **Wallet Files**: Rejected if other users can read them (use `chmod 600`)
- **API Keys**: Never commit API keys or secrets to version control
- **Wallet Security**: The server needs the key to sign, so use a wallet with only the funds to manage
- **Rate Limiting**: Built-in rate limiting for RPC and API calls
- **Limits**: `MAX_OPERATION_USD`, `MAX_SLIPPAGE_BPS` and `MAX_PRIORITY_FEE_LAMPORTS` apply to every operation, also to the ones of the strategies
- **Circuit Breaker**: Pauses the strategies after several failures

---

## 📊 API Endpoints

### Health & Metrics

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/health` | Health check |
| GET | `/api/v1/health/live` | The server is running |
| GET | `/api/v1/health/ready` | 503 without the RPC or the database |
| GET | `/api/v1/metrics` | Metrics for Prometheus |

### Positions

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/positions` | List all positions |
| GET | `/api/v1/positions/:address` | Get position details |
| POST | `/api/v1/positions` | Open new position |
| DELETE | `/api/v1/positions/:address` | Close position |
| POST | `/api/v1/positions/:address/rebalance` | Rebalance position |
| POST | `/api/v1/positions/:address/collect` | Collect fees |
| POST | `/api/v1/positions/:address/increase` | Add liquidity |
| POST | `/api/v1/positions/:address/decrease` | Remove part of the liquidity |
| POST | `/api/v1/positions/close-all` | Stop every strategy and close every position, also the ones with an operation running |

### Operations

Changing a position answers 202 with the `id` of an operation, that continues in the
background. Send your own `operation_id` when opening or increasing, to repeat a request
safely after a timeout.

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/operations` | Last operations |
| GET | `/api/v1/operations/:id` | Status, transactions and error |
| POST | `/api/v1/operations/:id/retry` | Continue a rebalance that failed with its tokens in the wallet |

### Strategies

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/strategies` | List all strategies |
| GET | `/api/v1/strategies/:id` | Get strategy details |
| POST | `/api/v1/strategies` | Create strategy |
| PUT | `/api/v1/strategies/:id` | Update strategy |
| DELETE | `/api/v1/strategies/:id` | Delete strategy |
| POST | `/api/v1/strategies/:id/start` | Start strategy |
| POST | `/api/v1/strategies/:id/stop` | Stop strategy |
| GET | `/api/v1/strategies/:id/performance` | PnL of its positions, open and closed |
| GET | `/api/v1/strategies/:id/results` | What each closed position made |
| GET | `/api/v1/strategies/:id/decisions` | What it decided, and why |

### Pools

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/pools` | Orca pools with the most volume |
| GET | `/api/v1/pools/:address` | Get pool details |
| GET | `/api/v1/pools/:address/state` | Get current pool state |
| GET | `/api/v1/pools/:address/history` | Hourly price and volume |

### Analytics

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/analytics/portfolio` | Portfolio analytics |
| POST | `/api/v1/analytics/simulate` | Simulate a position with the real history of a pool |

---

## 🐳 Docker Deployment

The project includes Docker images and a Compose file.

### Quick Start with Docker Compose

```bash
# Navigate to Docker directory
cd Docker

# Copy environment template, then set POSTGRES_PASSWORD and API_KEYS
cp .env.example .env

# Start all services
docker compose up -d

# View logs
docker compose logs -f
```

### Available Services

| Service | Port | Description |
|---------|------|-------------|
| Web | 3000 | Web dashboard, and proxy of the API |
| Prometheus | 9090 | Metrics collection |
| Grafana | 3001 | Monitoring dashboards |
| AlertManager | 9093 | Alert routing |

### Docker Images

Pre-built images are available on GitHub Container Registry:

```bash
# Pull images
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/api:latest
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/cli:latest
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/web:latest

# Run CLI commands
docker run --rm ghcr.io/joaquinbejar/clmm-liquidity-provider/cli:latest --help
```

### Building Images Locally

```bash
# Build all images
docker build -f Docker/api.Dockerfile -t clmm-lp-api .
docker build -f Docker/cli.Dockerfile -t clmm-lp-cli .
docker build -f Docker/web.Dockerfile -t clmm-lp-web .
```

### Monitoring Stack

Start the monitoring infrastructure:

```bash
cd Docker/monitoring
printf '%s' '<key>' > prometheus/api_key
docker compose --env-file ../.env -f docker-compose.monitoring.yml up -d
```

See [Docker/README.md](Docker/README.md) for the details.

Access dashboards:
- **Grafana**: http://localhost:3001
- **Prometheus**: http://localhost:9090
- **AlertManager**: http://localhost:9093

---

## 🧪 Load Testing

Load tests are implemented using [k6](https://k6.io/):

```bash
# The API needs a high limit: k6 is a single client
API_KEYS=<key> API_RATE_LIMIT_RPM=1000000 cargo run --release --bin clmm-lp-api

k6 run -e API_KEY=<key> tests/load/k6/api-load-test.js
k6 run -e API_KEY=<key> -e SCENARIO=load tests/load/k6/api-load-test.js
```

See [tests/load/k6/README.md](tests/load/k6/README.md) for the scenarios and their thresholds.

---

## 🔄 CI/CD Pipeline

The project uses GitHub Actions for continuous integration and deployment:

| Workflow | Trigger | Description |
|----------|---------|-------------|
| **Build** | Push/PR | Compile all crates |
| **Tests** | Push/PR | Run unit and integration tests, also with a local validator |
| **Lint** | Push/PR | Clippy linting |
| **Format** | Push/PR | rustfmt check |
| **Coverage** | Push/PR | Code coverage with Codecov |
| **Docker** | Push to main/tags | Build and push Docker images |
| **Semver** | Push/PR | Semantic versioning checks |

All workflows run on every push and pull request to ensure code quality.

---

## 🤝 Contributing

We welcome contributions! Please follow these steps:

1. Fork the repository
2. Create a feature branch: `git checkout -b feature/amazing-feature`
3. Make your changes and ensure tests pass: `make pre-push`
4. Commit with conventional commits: `git commit -m 'feat: add amazing feature'`
5. Push to your fork: `git push origin feature/amazing-feature`
6. Open a Pull Request

### Development Guidelines

- Follow Rust idioms and best practices
- Add documentation for all public items
- Write tests for new functionality
- Keep PRs focused and atomic
- Use `make lint-fix` before committing

---

## 📞 Contact

### **Contact Information**
- **Author**: Joaquín Béjar García
- **Email**: jb@taunais.com
- **Telegram**: [@joaquin_bejar](https://t.me/joaquin_bejar)
- **Repository**: <https://github.com/joaquinbejar/CLMM-Liquidity-Provider>

---

## ✍️ License

This project is dual-licensed under:

- **MIT License** ([LICENSE-MIT](./LICENSE-MIT) or http://opensource.org/licenses/MIT)
- **Apache License 2.0** ([LICENSE-APACHE](./LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)

You may choose either license.

---

## ⚠️ Disclaimer

This software is provided for educational and research purposes. Trading cryptocurrencies and providing liquidity involves significant risk. The authors are not responsible for any financial losses incurred through the use of this software. Always do your own research and never invest more than you can afford to lose.

<!-- related-projects:start -->
## Related projects

No other repositories by the same author depend on this project, and it depends on none of them. See all of them at <https://github.com/joaquinbejar?tab=repositories>.

<!-- related-projects:end -->
