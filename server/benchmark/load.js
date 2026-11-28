// SPDX-License-Identifier: AGPL-3.0-only
import { check } from 'k6';
import { SharedArray } from 'k6/data';
import exec from 'k6/execution';
import http from 'k6/http';

const profiles = new SharedArray('builders', () => open('/fixtures/projects.csv').trim().split('\n'));
const origin = 'https://ingress:8443';
const day = Number(__ENV.BASE_DAY);
const week = Array.from({ length: 8 }, (_, i) => (day + (17 + i) * 86400) * 1000).join(',');
const day0 = day + 23 * 86400;
const rate = Number(__ENV.RATE);
const revision = Number(__ENV.REVISION);
const reconnect = __ENV.RECONNECT === '1';

export const options = {
  discardResponseBodies: true,
  maxRedirects: 0,
  summaryTrendStats: ['avg', 'med', 'p(95)', 'p(99)', 'max'],
  scenarios: {
    reference: {
      executor: 'constant-arrival-rate',
      preAllocatedVUs: 32,
      maxVUs: 128,
      rate,
      timeUnit: '1s',
      duration: __ENV.DURATION,
      gracefulStop: '10s',
    },
  },
  thresholds: {
    checks: ['rate==1'],
    dropped_iterations: ['count==0'],
    http_req_failed: ['rate==0'],
    http_req_duration: ['p(95)<250', 'p(99)<1000'],
    'http_req_duration{kind:sync}': ['p(95)<250'],
    'http_req_duration{kind:week}': ['p(95)<250'],
  },
};

function cookie(id) {
  return { '__Host-tandem_session': String(id).padStart(43, 'a') };
}

export default function () {
  const index = exec.scenario.iterationInTest;
  if (index >= rate * 60) return;
  const slot = index % 100;
  let response;
  let expected = 200;
  let verified = true;
  if (slot < 20) {
    const writes = Math.floor(index / 100) * 20 + slot;
    const builder = reconnect ? Math.floor(writes / 7) + 3001 : writes + 1;
    const daysAgo = reconnect ? writes % 7 : 0;
    const [project] = profiles[builder - 1].split(',');
    const start = day0 - daysAgo * 86400;
    const intervals = Array.from({ length: 4 }, (_, part) => {
      const left = start + 610 + part * 300;
      return { start_s: left, end_s: left + 265 + Number(part < 3 || (builder - 1) * 24 + 23 - daysAgo < 2544),
        project, human_supported: part % 2 === 0 };
    });
    response = http.post(origin + '/v1/sync', JSON.stringify({ days: [{ day: start, revision, intervals }] }), {
      headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + String(builder).padStart(43, 'b') },
      tags: { name: 'POST sync', kind: 'sync' },
    });
    expected = 204;
  } else if (slot < 95) {
    const builder = (index * 37) % profiles.length + 1;
    response = http.get(origin + '/v1/dashboard/week?bounds=' + week, {
      cookies: cookie(builder),
      responseType: 'text',
      tags: { name: 'GET week', kind: 'week' },
    });
    if (response.status === 200) {
      const projects = response.json('projects');
      const expectedSeconds = 7 * 1063 + Math.min(7, Math.max(0, 2544 - (builder - 1) * 24 - 17));
      verified = projects.length === 1 && projects[0].tracked_ms.reduce((sum, ms) => sum + ms, 0) === expectedSeconds * 1000;
    }
  } else if (slot < 98) {
    response = http.get(origin + '/submissions', {
      cookies: cookie(index % 2000 + 1),
      tags: { name: 'GET submission list', kind: 'review' },
    });
  } else {
    const [, submission] = profiles[index % 2000].split(',');
    response = http.get(origin + '/submissions/' + submission, {
      cookies: cookie(15488),
      tags: { name: 'GET assigned submission', kind: 'review' },
    });
  }
  check(response, { 'expected response and data': r => r.status === expected && verified });
}
