// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { TandemError, TandemKey } from '../../src/index.js';
import { ORIGIN, json, scriptedFetch } from '../helpers.js';

const KEY = '0b9e4a3c-1f2d-4c5b-9a8e-7d6c5b4a3921'; // gitleaks:allow (made-up test key)

describe('TandemKey', () => {
  it('reads today with the key as a bearer and returns the published figure', async () => {
    const { fetch, calls } = scriptedFetch([json(200, { data: { grand_total: { total_seconds: 5400, text: '1 hr 30 mins' } } })]);
    const tandem = new TandemKey({ baseUrl: ORIGIN, apiKey: KEY, fetch });
    assert.deepEqual(await tandem.today(), { seconds: 5400, text: '1 hr 30 mins' });
    assert.equal(calls[0]?.url.pathname, '/api/compat/wakatime/v1/users/current/statusbar/today');
    assert.equal(calls[0]?.headers.get('authorization'), `Bearer ${KEY}`);
  });

  it('sends days as given and refuses anything that is not a day before a request is made', async () => {
    const { fetch, calls } = scriptedFetch([json(200, { data: [], total_seconds: 0 })]);
    const tandem = new TandemKey({ baseUrl: ORIGIN, apiKey: KEY, fetch });
    await tandem.summaries({ from: '2026-11-01', to: '2026-11-07', project: 'orchard' });
    assert.equal(calls[0]?.url.searchParams.get('from'), '2026-11-01');
    assert.equal(calls[0]?.url.searchParams.get('project'), 'orchard');
    await assert.rejects(() => tandem.summaries({ from: 'yesterday', to: '2026-11-07' }), TandemError);
    assert.equal(calls.length, 1);
  });

  it('refuses a key that is not the shape Setup gives, and does not retry a heartbeat post', async () => {
    assert.throws(() => new TandemKey({ baseUrl: ORIGIN, apiKey: 'nope' }), TandemError);
    const { fetch, calls } = scriptedFetch([json(503, { code: 'unavailable' })]);
    const tandem = new TandemKey({ baseUrl: ORIGIN, apiKey: KEY, fetch });
    await assert.rejects(() => tandem.heartbeats([{ time: 1_700_000_000, project: 'orchard' }]), TandemError);
    assert.equal(calls.length, 1, 'a post without an idempotency key is not sent twice');
    assert.equal(calls[0]?.method, 'POST');
    await assert.rejects(() => tandem.heartbeats([]), TandemError);
  });
});
