// SPDX-License-Identifier: AGPL-3.0-only
import { check, sleep } from 'k6';
import http from 'k6/http';

const origin = 'https://ingress:8443';
const canary = 'tangle-ingress-fixture-private';

export const options = {
  batch: 512,
  batchPerHost: 512,
  vus: 1,
  iterations: 1,
  thresholds: { checks: ['rate==1'], http_req_failed: ['rate==0'] },
};

http.setResponseCallback(http.expectedStatuses(204, 401, 413, 429));

export default function () {
  const credentials = {
    headers: { Origin: origin, 'Content-Type': 'application/x-www-form-urlencoded' },
  };
  const login = () => ({
    method: 'POST', url: `${origin}/login?fixture=${canary}`, body: `code=${canary}`, params: credentials,
  });
  const pairing = () => ({
    method: 'GET', url: `${origin}/v1/pairing`, params: { headers: { Authorization: `Bearer ${canary}` } },
  });
  const rejected = http.batch(Array.from({ length: 60 }, login));
  check(rejected, {
    'valid-size requests reach the app before the limit': responses => responses.some(r => r.status === 401),
    'the ingress limits a login burst': responses => responses.some(r => r.status === 429),
  });
  check(http.batch(Array.from({ length: 60 }, pairing)), {
    'the ingress also limits pairing requests': responses => responses.some(r => r.status === 429),
  });
  check(http.post(`${origin}/v1/sync?fixture=${canary}`, 'x'.repeat(512 * 1024 + 1)), {
    'the ingress rejects a body larger than 512 KiB': r => r.status === 413,
  });
  check(http.get(`${origin}/healthz`), {
    'the login limit leaves other routes available': r => r.status === 204,
  });
  const health = `${origin}/healthz?fixture=${canary}`;
  check(http.batch(Array(512).fill(health)), {
    'the shared limit applies outside login and pairing': responses => responses.some(r => r.status === 429),
  });
  sleep(0.5);
  check(http.get(health), {
    'requests recover after the shared burst': r => r.status === 204,
  });
}
