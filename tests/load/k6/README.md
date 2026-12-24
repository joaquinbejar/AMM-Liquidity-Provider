# Load Testing with k6

Load test of the API with [k6](https://k6.io/). It only reads: it does not create
strategies or positions.

## Running

Install k6 with `brew install k6`, or follow its
[installation guide](https://grafana.com/docs/k6/latest/set-up/install-k6/).

The API allows 100 requests per minute and client, and k6 is a single client. Start
the API with a higher limit, or most requests fail with a 429:

```bash
API_KEYS=<key> API_RATE_LIMIT_RPM=1000000 cargo run --release --bin clmm-lp-api
```

A key with the `read_only` role, the default one, is enough:

```bash
# Smoke test
k6 run -e API_KEY=<key> tests/load/k6/api-load-test.js

# Another scenario, or another server
k6 run -e API_KEY=<key> -e SCENARIO=load tests/load/k6/api-load-test.js
k6 run -e API_KEY=<key> -e API_BASE_URL=https://api.example.com tests/load/k6/api-load-test.js

# With Docker, against an API in the same machine
docker run --rm -i -e API_KEY=<key> -e API_BASE_URL=http://host.docker.internal:8080 \
  grafana/k6 run - < tests/load/k6/api-load-test.js

# Save every measure
mkdir -p tests/load/k6/results
k6 run -e API_KEY=<key> --out json=tests/load/k6/results/run.json tests/load/k6/api-load-test.js
```

Do not run `load`, `stress` or `spike` against a server that others use.

## Scenarios

| Scenario | Description | Duration | Users |
|----------|-------------|----------|-------|
| `smoke` (default) | Verify that everything answers | 30s | 1 |
| `load` | Normal use | 9m | 20 to 50 |
| `stress` | Find the limit | 16m | 100 to 200 |
| `spike` | Sudden traffic | 1m 20s | 100 |

## Thresholds

k6 ends with an error if any of these fails:

| Metric | Threshold |
|--------|-----------|
| Failed requests | < 1% |
| Correct answers | > 99% |
| All requests | P95 < 500ms, P99 < 1000ms |
| Liveness | P95 < 100ms |
| Health | P95 < 1000ms: one request every 10 seconds waits for the Solana RPC |
| Positions, strategies and pools | P95 < 300ms |

## Troubleshooting

- **Status 401**: the key is not in `API_KEYS`.
- **Status 429**: raise `API_RATE_LIMIT_RPM`.
- **Status 503 in pools**: the server cannot reach the Orca API.
- **Slow answers**: compare them with the `API Overview` dashboard of Grafana.
