# Docker Deployment

This directory contains Docker configuration for deploying the CLMM Liquidity Provider stack.

## Contents

| File | Description |
|------|-------------|
| `docker-compose.yml` | Docker Compose/Swarm configuration |
| `docker-compose.execution.yml` | Adds the wallet, to sign real transactions |
| `api.Dockerfile` | API server image |
| `cli.Dockerfile` | CLI tool image |
| `web.Dockerfile` | Web dashboard image |
| `nginx.conf` | Nginx configuration for web dashboard |
| `.env.example` | Environment variables template |

## Quick Start

### Docker Compose

```bash
cp .env.example .env
# Edit .env: POSTGRES_PASSWORD, and API_KEYS or JWT_SECRET, are required

docker compose up -d
docker compose logs -f
docker compose down
```

The dashboard is at <http://localhost:3000>, and the API at <http://localhost:3000/api/v1>.
The API has no port of its own: it trusts the client address that the proxy sends.

### Docker Swarm

```bash
docker swarm init

# Swarm does not read .env
set -a; . ./.env; set +a
docker stack deploy -c docker-compose.yml clmm-lp

docker service logs clmm-lp_api -f
docker service scale clmm-lp_api=3 clmm-lp_web=3
docker stack rm clmm-lp
```

## Real Execution

By default everything is a dry run. To let the API sign transactions, set `WALLET_FILE`
and `WALLET_UID` in `.env`, check the limits below them, and add the second file:

```bash
docker compose -f docker-compose.yml -f docker-compose.execution.yml up -d
```

The wallet is mounted as a secret: it is not in the image nor in the environment. Use a
wallet with only the funds to manage, and try it first with small limits.

## Building Images Locally

```bash
# From the repository root
cd ..

# Build API image
docker build -f Docker/api.Dockerfile -t clmm-lp-api .

# Build CLI image
docker build -f Docker/cli.Dockerfile -t clmm-lp-cli .

# Build Web image
docker build -f Docker/web.Dockerfile -t clmm-lp-web .
```

## Using Pre-built Images

Images are automatically built and pushed to GitHub Container Registry on every release:

```bash
# Pull images
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/api:latest
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/cli:latest
docker pull ghcr.io/joaquinbejar/clmm-liquidity-provider/web:latest
```

## Running CLI Commands

```bash
# Update the database tables. The API also does it when it starts
docker run --rm \
  -e DATABASE_URL=postgres://user:pass@host:5432/db \
  ghcr.io/joaquinbejar/clmm-liquidity-provider/cli:latest \
  db init

# Analyze a pool
docker run --rm \
  ghcr.io/joaquinbejar/clmm-liquidity-provider/cli:latest \
  analyze --pool <POOL_ADDRESS> --days 30
```

## Replicas

Every API replica answers requests, but only one executes strategies and sends alerts:
the one that holds a lock in PostgreSQL. If it stops, another one takes its place in a
few seconds. `clmm_leader` in the metrics shows which one it is.

## Service Ports

| Service | Internal Port | External Port |
|---------|---------------|---------------|
| Web dashboard and proxy of the API | 8080 | 3000 (`WEB_PORT`) |
| API | 8080 | none |
| PostgreSQL | 5432 | none |

## Health Checks

- **PostgreSQL**: `pg_isready`
- **API**: `GET /api/v1/health/live`. `/api/v1/health/ready` answers 503 without the RPC or the database
- **Web**: `GET /health`

## Monitoring

Prometheus, Grafana, Alertmanager and Loki, with ports only for this machine:

```bash
cd monitoring

# One of the keys of API_KEYS. read_only is enough
printf '%s' '<key>' > prometheus/api_key

# Also set GRAFANA_ADMIN_PASSWORD in .env
docker compose --env-file ../.env -f docker-compose.monitoring.yml up -d
```

The logs of the containers are in Grafana, in Explore: choose Loki and
`{service="clmm-api"}`. Alloy reads them from `/var/lib/docker/containers`.

Set a channel in `alertmanager/alertmanager.yml` to get the alerts. In Swarm, change
`api` to `tasks.api` in `prometheus/prometheus.yml`.

## Resource Limits

Default resource limits (configurable in docker-compose.yml):

| Service | CPU Limit | Memory Limit |
|---------|-----------|--------------|
| PostgreSQL | 1 | 1GB |
| API | 2 | 2GB |
| Web | 0.5 | 256MB |

## Volumes

- `postgres_data`: Persistent PostgreSQL data

It is mounted in `/var/lib/postgresql`, as PostgreSQL 18 needs. Data of an older version
is not converted: export it with `pg_dump` before updating, and import it later.

## Networks

- `clmm-network`: an overlay network in Swarm, and a bridge in Compose

## Security Notes

1. **Set `POSTGRES_PASSWORD` and `API_KEYS` or `JWT_SECRET`**: there are no defaults, and the stack does not start without them
2. **Use secrets management** for sensitive values
3. **Enable TLS** for external access
4. **Restrict network access** to necessary ports only
