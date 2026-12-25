// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { Tandem, TandemError } from '../../src/index.js';
import { ORIGIN, TOKEN, json, scriptedFetch } from '../helpers.js';

const PROJECT = '6d4d39f0-b925-4ce6-8ac0-0650f5d1a479';
const MEASUREMENT = '0b9e4a3c-1f2d-4c5b-9a8e-7d6c5b4a3921';
const REQUEST = '7c1f9a02-5e6b-4d38-9f01-2a3b4c5d6e7f';
const WINDOW = { from: '2026-11-01T00:00:00Z', to: '2026-11-30T00:00:00Z' };

const timeResult = (total: number | null) => ({
  project_id: PROJECT,
  from: WINDOW.from,
  to: WINDOW.to,
  total_seconds: total,
  total_milliseconds: (total ?? 0) * 1000,
  metric_definition: 'human_productive_time_estimate',
  policy_id: 'strict-v1',
  policy_digest: 'sha256:example',
  revision: 'rev_187',
  status: 'supported',
  provisional: false,
  as_of: '2026-11-30T00:03:02Z',
});

describe('reads', () => {
  it('projects.time sends from and to as RFC 3339 and keeps total_seconds null distinct from zero', async () => {
    const { fetch, calls } = scriptedFetch([json(200, timeResult(null)), json(200, timeResult(0))]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const none = await client.projects.time(PROJECT, WINDOW);
    assert.equal(none.total_seconds, null, 'no usable records');
    const zero = await client.projects.time(PROJECT, WINDOW);
    assert.equal(zero.total_seconds, 0, 'a real zero');
    assert.equal(zero.total_milliseconds, 0, 'the exact figure agrees with the display one');
    assert.equal(calls[0]?.url.pathname, `/api/v1/projects/${PROJECT}/time`);
    assert.equal(calls[0]?.url.searchParams.get('from'), WINDOW.from);
    assert.equal(calls[0]?.url.searchParams.get('to'), WINDOW.to);
    assert.equal(calls[0]?.headers.get('authorization'), `Bearer ${TOKEN}`);
  });

  it('converts Date objects to UTC RFC 3339', async () => {
    const { fetch, calls } = scriptedFetch([json(200, timeResult(60))]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    await client.time.get({ from: new Date('2026-11-01T00:00:00Z'), to: new Date('2026-11-30T00:00:00Z') });
    assert.equal(calls[0]?.url.searchParams.get('from'), '2026-11-01T00:00:00.000Z');
    assert.equal(calls[0]?.url.pathname, '/api/v1/time');
  });

  it('days.get and projects.days hit the right routes and return the Days shape', async () => {
    const days = { policy_id: 'strict-v1', revision: 'rev_187', days: [{ date: '2026-11-01', project_id: PROJECT, total_seconds: 0, direct_seconds: 0, inferred_seconds: 0 }] };
    const { fetch, calls } = scriptedFetch([json(200, days), json(200, days)]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    assert.equal((await client.days.get(WINDOW)).days.length, 1);
    await client.projects.days(PROJECT, WINDOW);
    assert.equal(calls[0]?.url.pathname, '/api/v1/days');
    assert.equal(calls[1]?.url.pathname, `/api/v1/projects/${PROJECT}/days`);
  });

  it('projects.list, projects.get, projects.analytics and me.get', async () => {
    const project = { id: PROJECT, name: 'Orchard', repo_url: '', public: false, archived: false };
    const analytics = { agent_wall_seconds: 0, alongside_agent_seconds: 0, harnesses: [] };
    const { fetch, calls } = scriptedFetch([json(200, [project]), json(200, project), json(200, analytics), json(200, { id: PROJECT, handle: 'ada' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    assert.equal((await client.projects.list())[0]?.name, 'Orchard');
    assert.equal((await client.projects.get(PROJECT)).id, PROJECT);
    assert.equal((await client.projects.analytics(PROJECT, WINDOW)).alongside_agent_seconds, 0);
    assert.equal((await client.me.get()).handle, 'ada');
    assert.equal(calls[2]?.url.pathname, `/api/v1/projects/${PROJECT}/analytics`);
  });
});

describe('measurements and evidence', () => {
  it('measurements.create posts snake_case JSON with an Idempotency-Key and expected_revision', async () => {
    const created = { id: MEASUREMENT, expires_at: '2027-02-28T00:00:00Z', superseded: false, ...timeResult(3600) };
    const { fetch, calls } = scriptedFetch([json(201, created)]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const measurement = await client.measurements.create({ projectId: PROJECT, ...WINDOW, expectedRevision: 'rev_187', idempotencyKey: 'order-42' });
    assert.equal(measurement.total_seconds, 3600);
    const call = calls[0];
    assert.equal(call?.method, 'POST');
    assert.equal(call?.url.pathname, '/api/v1/measurements');
    assert.equal(call?.headers.get('idempotency-key'), 'order-42');
    assert.equal(call?.headers.get('content-type'), 'application/json');
    assert.deepEqual(JSON.parse(call?.body ?? '{}'), { project_id: PROJECT, from: WINDOW.from, to: WINDOW.to, expected_revision: 'rev_187' });
  });

  it('measurements.create makes a fresh key when none is given, and sends no revision field', async () => {
    const { fetch, calls } = scriptedFetch([json(201, { id: MEASUREMENT })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    await client.measurements.create({ projectId: PROJECT, ...WINDOW });
    await client.measurements.create({ projectId: PROJECT, ...WINDOW });
    const first = calls[0]?.headers.get('idempotency-key') ?? '';
    assert.ok(first.length >= 16 && first !== calls[1]?.headers.get('idempotency-key'));
    assert.ok(!('expected_revision' in JSON.parse(calls[0]?.body ?? '{}')));
  });

  it('measurements.get and evidence.summary for a measurement and for a project', async () => {
    const evidence = { status: 'supported', reasons: [], total_milliseconds: 60_000, credit: [{ code: 'typing', explanation: 'Your edits', seconds: 60, milliseconds: 60_000 }], sources: ['vscode'] };
    const { fetch, calls } = scriptedFetch([json(200, { id: MEASUREMENT }), json(200, evidence), json(200, evidence)]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    assert.equal((await client.measurements.get(MEASUREMENT)).id, MEASUREMENT);
    assert.equal((await client.evidence.summary({ measurementId: MEASUREMENT })).credit[0]?.seconds, 60);
    assert.equal((await client.evidence.summary({ projectId: PROJECT, ...WINDOW })).total_milliseconds, 60_000);
    await client.evidence.summary({ projectId: PROJECT, from: WINDOW.from, to: WINDOW.to });
    assert.equal(calls[1]?.url.pathname, `/api/v1/measurements/${MEASUREMENT}/evidence`);
    assert.equal(calls[2]?.url.pathname, `/api/v1/projects/${PROJECT}/evidence`);
    assert.equal(calls[2]?.url.searchParams.get('to'), WINDOW.to);
  });

  it('evidence.requests.create posts snake_case and reads a request back by id', async () => {
    const asked = {
      id: REQUEST, measurement_id: MEASUREMENT, project_id: PROJECT, request_key: 'hackathon-42',
      purpose: 'verification', extra: ['intervals'], status: 'awaiting_owner',
      created_at: '2026-11-30T00:00:00Z', seed_commitment: 'a'.repeat(64), note: '',
      summary: { ...timeResult(3600), superseded: false },
    };
    const { fetch, calls } = scriptedFetch([json(201, asked), json(200, asked)]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const made = await client.evidence.requests.create(MEASUREMENT, {
      requestKey: 'hackathon-42', purpose: 'verification', extra: ['intervals'],
    });
    assert.equal(calls[0]?.method, 'POST');
    assert.equal(calls[0]?.url.pathname, `/api/v1/measurements/${MEASUREMENT}/evidence-requests`);
    assert.deepEqual(JSON.parse(calls[0]?.body ?? ''), { request_key: 'hackathon-42', purpose: 'verification', extra: ['intervals'] });
    assert.equal(made.status, 'awaiting_owner');
    assert.equal(made.summary.total_seconds, 3600);
    const again = await client.evidence.requests.get(REQUEST);
    assert.equal(calls[1]?.url.pathname, `/api/v1/evidence-requests/${REQUEST}`);
    assert.equal(again.seed_commitment, asked.seed_commitment);
    assert.equal(calls[1]?.headers.get('authorization'), `Bearer ${TOKEN}`);
  });

  it('a dispute sends exact bounds and rejects a broader request before sending', async () => {
    const { fetch, calls } = scriptedFetch([json(201, {})]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const intervalWindow = { startMs: 1234, endMs: 121234 };
    await client.evidence.requests.create(MEASUREMENT, {
      requestKey: 'd', purpose: 'dispute', extra: ['intervals'], intervalWindow,
    });
    assert.deepEqual(JSON.parse(calls[0]!.body!), { request_key: 'd', purpose: 'dispute',
      extra: ['intervals'], interval_from_ms: 1234, interval_to_ms: 121234 });
    await assert.rejects(() => client.evidence.requests.create(MEASUREMENT, {
      requestKey: 'd', purpose: 'dispute', extra: ['devices'], intervalWindow,
    }));
    assert.equal(calls.length, 1);
  });

  it('a request that asks for nothing more sends no extra field', async () => {
    const { fetch, calls } = scriptedFetch([json(201, { id: REQUEST, extra: [] })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    await client.evidence.requests.create(MEASUREMENT, { requestKey: 'k', purpose: 'audit' });
    assert.deepEqual(JSON.parse(calls[0]?.body ?? ''), { request_key: 'k', purpose: 'audit' });
  });
});

describe('evidence request checks run before any request', () => {
  it('refuses an empty or long request key and a bad id without sending', async () => {
    const { fetch, calls } = scriptedFetch([json(201, {})]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const cases: Array<() => Promise<unknown>> = [
      () => client.evidence.requests.create(MEASUREMENT, { requestKey: '', purpose: 'audit' }),
      () => client.evidence.requests.create(MEASUREMENT, { requestKey: 'x'.repeat(201), purpose: 'audit' }),
      () => client.evidence.requests.create('not-a-uuid', { requestKey: 'k', purpose: 'audit' }),
      () => client.evidence.requests.get('not-a-uuid'),
    ];
    for (const attempt of cases) {
      await assert.rejects(attempt(), (e: unknown) => e instanceof TandemError && e.code === 'invalid_argument');
    }
    assert.equal(calls.length, 0);
  });
});

describe('client-side checks run before any request', () => {
  it('refuses bad ids, date-only strings, bad windows and empty keys without sending', async () => {
    const { fetch, calls } = scriptedFetch([json(200, {})]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const cases: Array<() => Promise<unknown>> = [
      () => client.projects.get('not-a-uuid'),
      () => client.time.get({ from: '2026-11-01', to: '2026-11-30' }),
      () => client.time.get({ from: '2026-11-30T00:00:00Z', to: '2026-11-01T00:00:00Z' }),
      () => client.time.get({ from: '2025-01-01T00:00:00Z', to: '2026-11-30T00:00:00Z' }),
      () => client.measurements.create({ projectId: PROJECT, ...WINDOW, idempotencyKey: '' }),
    ];
    for (const attempt of cases) {
      await assert.rejects(attempt(), (e: unknown) => e instanceof TandemError && e.code === 'invalid_argument');
    }
    assert.equal(calls.length, 0);
  });

  it('setAccessToken swaps the bearer for later calls', async () => {
    const { fetch, calls } = scriptedFetch([json(200, { id: PROJECT, handle: 'ada' }), json(200, { id: PROJECT, handle: 'ada' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: 'old', fetch });
    await client.me.get();
    client.setAccessToken('new');
    await client.me.get();
    assert.equal(calls[0]?.headers.get('authorization'), 'Bearer old');
    assert.equal(calls[1]?.headers.get('authorization'), 'Bearer new');
  });
});

describe('the owner-only comparison', () => {
  it('is not reachable from the SDK, which authenticates as a program', async () => {
    // The experimental read is session-only, so no bearer-authorized client can call it and no type is exported for it.
    const surface = await import('../../src/index.js');
    assert.deepEqual(Object.keys(surface).filter((name) => /experimental|shadow/i.test(name)), []);
    const { fetch } = scriptedFetch([]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    assert.deepEqual(Object.keys(client).filter((name) => /experimental|shadow/i.test(name)), []);
  });
});
