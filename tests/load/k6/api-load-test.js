// Load test of the API. See README.md
//
//   k6 run -e API_KEY=<key> tests/load/k6/api-load-test.js
//   k6 run -e API_KEY=<key> -e SCENARIO=load tests/load/k6/api-load-test.js

import http from 'k6/http';
import { check, sleep, group } from 'k6';

const API = `${__ENV.API_BASE_URL || 'http://localhost:8080'}/api/v1`;
const SCENARIO = __ENV.SCENARIO || 'smoke';

const ramp = (...stages) => ({
  executor: 'ramping-vus',
  startVUs: 0,
  stages: stages.map(([duration, target]) => ({ duration, target })),
});

const SCENARIOS = {
  // Verify that everything answers
  smoke: { executor: 'constant-vus', vus: 1, duration: '30s' },
  // Normal use
  load: ramp(['1m', 20], ['3m', 20], ['1m', 50], ['3m', 50], ['1m', 0]),
  // Find the limit
  stress: ramp(['2m', 100], ['5m', 100], ['2m', 200], ['5m', 200], ['2m', 0]),
  // Sudden traffic
  spike: ramp(['10s', 100], ['1m', 100], ['10s', 0]),
};

if (!SCENARIOS[SCENARIO]) {
  throw new Error(`SCENARIO must be one of: ${Object.keys(SCENARIOS).join(', ')}`);
}

export const options = {
  scenarios: { [SCENARIO]: SCENARIOS[SCENARIO] },
  summaryTrendStats: ['avg', 'med', 'p(95)', 'p(99)', 'max'],
  thresholds: {
    http_req_failed: ['rate<0.01'],
    checks: ['rate>0.99'],
    http_req_duration: ['p(95)<500', 'p(99)<1000'],
    'http_req_duration{name:live}': ['p(95)<100'],
    // Every 10 seconds, one of these requests waits for the Solana RPC
    'http_req_duration{name:health}': ['p(95)<1000'],
    'http_req_duration{name:positions}': ['p(95)<300'],
    'http_req_duration{name:strategies}': ['p(95)<300'],
    'http_req_duration{name:pools}': ['p(95)<300'],
  },
};

const headers = __ENV.API_KEY ? { 'X-API-Key': __ENV.API_KEY } : {};

const get = (path, name) => http.get(`${API}${path}`, { headers, tags: { name } });

/** Requests a list, and checks that it has the expected format. */
function checkList(path, name) {
  const response = get(path, name);
  check(response, {
    [`${name}: status is 200`]: (r) => r.status === 200,
    [`${name}: has the list and its total`]: (r) => {
      const body = r.status === 200 ? r.json() : {};
      return Array.isArray(body[name]) && body.total === body[name].length;
    },
  });
}

export function setup() {
  // The first request of the pools waits for the Orca API
  const response = get('/pools', 'setup');
  if (response.status === 401) {
    throw new Error('The API needs a key: use -e API_KEY=<key>');
  }
  if (response.status !== 200) {
    throw new Error(`The API does not answer: ${response.status} ${response.error}`);
  }
}

export default function () {
  group('Health', () => {
    for (const [path, name] of [['/health/live', 'live'], ['/health', 'health']]) {
      check(get(path, name), { [`${name}: status is 200`]: (r) => r.status === 200 });
    }
  });
  sleep(0.5);

  group('Lists', () => {
    for (const name of ['positions', 'strategies', 'pools']) {
      checkList(`/${name}`, name);
      sleep(0.5);
    }
  });

  group('Analytics', () => {
    check(get('/analytics/portfolio', 'portfolio'), {
      'portfolio: status is 200': (r) => r.status === 200,
    });
  });
  sleep(1);
}
