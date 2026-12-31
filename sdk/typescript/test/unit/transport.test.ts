// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { Tandem, TandemError } from '../../src/index.js';
import { ORIGIN, TOKEN, json, problem, scriptedFetch } from '../helpers.js';

const PROJECT = '6d4d39f0-b925-4ce6-8ac0-0650f5d1a479';
const FAST = { retryBaseDelayMs: 1 };

async function failure(promise: Promise<unknown>): Promise<TandemError> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof TandemError, `expected TandemError, got ${String(error)}`);
    return error;
  }
  assert.fail('expected a TandemError');
}

describe('error mapping', () => {
  it('maps problem+json to code, status and request id, without the body', async () => {
    const { fetch } = scriptedFetch([problem(404, 'not_found', 'Nothing here.', { 'x-request-id': 'req_1' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    const error = await failure(client.projects.get(PROJECT));
    assert.equal(error.code, 'not_found');
    assert.equal(error.status, 404);
    assert.equal(error.requestId, 'req_1');
    assert.equal(error.message, 'Nothing here.');
  });

  it('maps RFC 6749 bodies from the token endpoint to their error code', async () => {
    const { fetch } = scriptedFetch([json(400, { error: 'invalid_grant' })]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    const error = await failure(client.oauth.refresh({ clientId: PROJECT, refreshToken: 'old' }));
    assert.equal(error.code, 'invalid_grant');
    assert.equal(error.status, 400);
    assert.ok(!error.message.includes('old'), 'the refresh token must not appear in messages');
  });

  it('reports a non-JSON success body as invalid_response', async () => {
    const { fetch } = scriptedFetch([new Response('<html>', { status: 200, headers: { 'content-type': 'text/html' } })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    assert.equal((await failure(client.me.get())).code, 'invalid_response');
  });

  it('reports a missing token before any request is sent', async () => {
    const { fetch, calls } = scriptedFetch([json(200, [])]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    assert.equal((await failure(client.projects.list())).code, 'no_access_token');
    assert.equal(calls.length, 0);
  });

  it('times out an attempt with the timeout code', async () => {
    const fetch = (_url: URL, init: RequestInit) =>
      new Promise<Response>((_resolve, reject) => {
        // AbortSignal.timeout is unref'd; a ref'd timer keeps this test's loop alive until the abort.
        const keepAlive = setTimeout(() => undefined, 1000);
        init.signal?.addEventListener('abort', () => {
          clearTimeout(keepAlive);
          reject(new DOMException('aborted', 'AbortError'));
        });
      });
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, timeoutMs: 15, retries: 0 });
    assert.equal((await failure(client.me.get())).code, 'timeout');
  });

  it('honours a caller AbortSignal as aborted, not timeout', async () => {
    const controller = new AbortController();
    const fetch = (_url: URL, init: RequestInit) =>
      new Promise<Response>((_resolve, reject) => {
        const keepAlive = setTimeout(() => undefined, 1000);
        init.signal?.addEventListener('abort', () => {
          clearTimeout(keepAlive);
          reject(new DOMException('aborted', 'AbortError'));
        });
        queueMicrotask(() => controller.abort());
      });
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 0 });
    assert.equal((await failure(client.me.get({ signal: controller.signal }))).code, 'aborted');
  });

  it('maps a thrown fetch error to network', async () => {
    const fetch = async () => {
      throw new TypeError('fetch failed');
    };
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 0 });
    assert.equal((await failure(client.me.get())).code, 'network');
  });
});

describe('retry rules', () => {
  it('retries a GET on 503, then returns the success', async () => {
    const { fetch, calls } = scriptedFetch([problem(503, 'unavailable', 'Try again shortly.'), problem(503, 'unavailable', 'x'), json(200, { id: PROJECT, handle: 'ada' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, ...FAST });
    const me = await client.me.get();
    assert.equal(me.handle, 'ada');
    assert.equal(calls.length, 3);
  });

  it('gives up after the bounded retries and throws the last error', async () => {
    const { fetch, calls } = scriptedFetch([problem(502, 'unavailable', 'x')]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 2, ...FAST });
    assert.equal((await failure(client.me.get())).status, 502);
    assert.equal(calls.length, 3);
  });

  it('never retries the token exchange, even on 503', async () => {
    const { fetch, calls } = scriptedFetch([problem(503, 'unavailable', 'x')]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch, ...FAST });
    await failure(client.oauth.exchange({ clientId: PROJECT, code: 'c', redirectUri: 'https://app.test/cb', codeVerifier: 'v'.repeat(50) }));
    assert.equal(calls.length, 1);
  });

  it('never retries refresh or revoke, even on a network error', async () => {
    const fetch = async () => {
      throw new TypeError('reset');
    };
    const client = new Tandem({ baseUrl: ORIGIN, fetch, ...FAST, retries: 5 });
    assert.equal((await failure(client.oauth.refresh({ clientId: PROJECT, refreshToken: 'r' }))).code, 'network');
    assert.equal((await failure(client.oauth.revoke({ clientId: PROJECT, token: 't' }))).code, 'network');
    let seen = 0;
    const counting = async () => {
      seen++;
      throw new TypeError('reset');
    };
    await failure(new Tandem({ baseUrl: ORIGIN, fetch: counting, ...FAST, retries: 5 }).oauth.revoke({ clientId: PROJECT, token: 't' }));
    assert.equal(seen, 1);
  });

  it('retries a measurement create only with the same idempotency key on every attempt', async () => {
    const measurement = { id: PROJECT, expires_at: '2026-12-30T00:00:00Z', superseded: false };
    const { fetch, calls } = scriptedFetch([problem(503, 'unavailable', 'x'), json(201, measurement)]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, ...FAST });
    await client.measurements.create({ projectId: PROJECT, from: '2026-11-01T00:00:00Z', to: '2026-11-30T00:00:00Z', idempotencyKey: 'key-1' });
    assert.equal(calls.length, 2);
    assert.equal(calls[0]?.headers.get('idempotency-key'), 'key-1');
    assert.equal(calls[1]?.headers.get('idempotency-key'), 'key-1');
  });

  it('waits Retry-After on 429 before the next attempt', async () => {
    const { fetch, calls } = scriptedFetch([problem(429, 'rate_limited', 'Too many requests.', { 'retry-after': '0' }), json(200, { id: PROJECT, handle: 'ada' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, ...FAST });
    assert.equal((await client.me.get()).handle, 'ada');
    assert.equal(calls.length, 2);
  });

  it('does not wait a Retry-After longer than the bound; it throws with the delay', async () => {
    const { fetch, calls } = scriptedFetch([problem(429, 'rate_limited', 'Too many requests.', { 'retry-after': '3600' })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, ...FAST });
    const error = await failure(client.me.get());
    assert.equal(error.code, 'rate_limited');
    assert.equal(error.retryAfterSeconds, 3600);
    assert.equal(calls.length, 1);
  });

  it('does not follow redirects, so the Authorization header never leaves the origin', async () => {
    const { fetch, calls } = scriptedFetch([new Response(null, { status: 302, headers: { location: 'https://evil.test/steal' } })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 0 });
    assert.equal((await failure(client.me.get())).code, 'redirect_refused');
    assert.equal(calls.length, 1);
    assert.equal(calls[0]?.redirect, 'manual');
  });
});

describe('base URL rules', () => {
  it('accepts https and http on localhost, 127.0.0.1 and [::1]', () => {
    for (const baseUrl of ['https://tandem.example', 'http://localhost:8080', 'http://127.0.0.1:8080', 'http://[::1]:8080']) {
      assert.doesNotThrow(() => new Tandem({ baseUrl }));
    }
  });

  it('refuses plain http to any other host', () => {
    assert.throws(() => new Tandem({ baseUrl: 'http://tandem.example' }), (e: unknown) => e instanceof TandemError && e.code === 'insecure_base_url');
  });

  it('refuses a base URL with a path, query or credentials', () => {
    for (const baseUrl of ['https://tandem.example/api', 'https://tandem.example?x=1', 'https://user:pw@tandem.example']) {
      assert.throws(() => new Tandem({ baseUrl }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_argument');
    }
  });
});

describe('transport output', () => {
  it('sends no bearer on token endpoints and resolves an empty 200 from revoke', async () => {
    const { fetch, calls } = scriptedFetch([new Response(null, { status: 200 })]);
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: TOKEN, fetch });
    await client.oauth.revoke({ clientId: PROJECT, token: 'x' });
    assert.equal(calls[0]?.headers.get('authorization'), null);
    assert.equal(calls[0]?.url.origin, ORIGIN);
  });
});

describe('ordinary request grant and body lifetime', () => {
  it('never retries a write after a different account becomes current', async () => {
    let client!: Tandem;
    let seen = 0;
    const fetch = async (_url: URL, _init: RequestInit) => {
      seen++;
      if (seen === 1) {
        client.setAccessToken('other-test-token');
        return problem(503, 'unavailable', 'retry');
      }
      return json(201, {id:PROJECT});
    };
    client = new Tandem({baseUrl:ORIGIN, accessToken:TOKEN, fetch, ...FAST});
    const err = await failure(client.measurements.create({projectId:PROJECT,from:'2026-11-01T00:00:00Z',to:'2026-11-30T00:00:00Z',idempotencyKey:'fixed-test-key'}));
    assert.equal(err.code, 'authorization_changed');
    assert.equal(seen,1);
  });

  it('does not give a stale read to the newly selected account even after switching back', async () => {
    let client!: Tandem;
    const fetch = async () => {
      client.setAccessToken('other-test-token');
      client.setAccessToken(TOKEN);
      return json(200, {id:PROJECT, handle:'ada'});
    };
    client = new Tandem({baseUrl:ORIGIN,accessToken:TOKEN,fetch});
    assert.equal((await failure(client.me.get())).code,'authorization_changed');
  });

  it('maps body timeout to a retryable timeout, not invalid JSON', async () => {
    let attempts = 0;
    const fetch = async (_url: URL, init: RequestInit) => {
      attempts++;
      if (attempts === 2) return json(200, {id:PROJECT,handle:'ada'});
      const body = new ReadableStream<Uint8Array>({
        start(c) {
          const keepAlive = setTimeout(()=>undefined,1000);
          init.signal?.addEventListener('abort',()=>{
            clearTimeout(keepAlive); c.error(new DOMException('body abort','AbortError'));
          },{once:true});
        }
      });
      return new Response(body,{status:200,headers:{'content-type':'application/json'}});
    };
    const client = new Tandem({baseUrl:ORIGIN,accessToken:TOKEN,fetch,timeoutMs:20,retries:1,...FAST});
    assert.equal((await client.me.get()).handle,'ada');
    assert.equal(attempts,2);
  });

  it('maps body cancellation on a server error to aborted', async () => {
    const controller = new AbortController();
    const fetch = async (_url: URL, init: RequestInit) => {
      const body = new ReadableStream<Uint8Array>({
        start(c) {
          init.signal?.addEventListener('abort',()=>c.error(new DOMException('body abort','AbortError')),{once:true});
          queueMicrotask(()=>controller.abort());
        }
      });
      return new Response(body,{status:503,headers:{'content-type':'application/problem+json'}});
    };
    const client = new Tandem({baseUrl:ORIGIN,accessToken:TOKEN,fetch,retries:0});
    assert.equal((await failure(client.me.get({signal:controller.signal}))).code,'aborted');
  });
});

describe('known HTTP headers survive interrupted error bodies', () => {
  for (const status of [400, 401, 403, 429, 503]) {
    it(`preserves HTTP ${status}, its request id and allowed backoff when its body fails`, async () => {
      let attempts = 0;
      const fetch = async () => {
        if (++attempts !== 1) return json(200, { handle: 'should not be returned' });
        const body = new ReadableStream<Uint8Array>({ start(c) { c.error(new TypeError('synthetic body interruption')); } });
        return new Response(body, {status, headers: {'content-type': 'application/problem+json',
          'retry-after': '120', 'x-request-id': 'from-headers'}});
      };
      const c = new Tandem({baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 1, maxRetryAfterMs: 1000, ...FAST});
      const err = await failure(c.me.get());
      assert.equal(attempts, 1);
      assert.equal(err.status, status);
      assert.equal(err.code, status === 429 ? 'rate_limited' : 'http_error');
      assert.equal(err.retryAfterSeconds, 120);
      assert.equal(err.requestId, 'from-headers');
      assert.equal(err.message, `HTTP ${status}`);
    });
  }
  it('keeps a known 503 retryable when its interrupted body has no backoff', async () => {
    let attempts = 0;
    const fetch = async () => ++attempts === 1
      ? new Response(new ReadableStream({ start(c) { c.error(new Error('interrupted')); }}), { status: 503 })
      : json(200, {handle: 'yes'});
    const c = new Tandem({baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 1, ...FAST});
    assert.equal((await c.me.get()).handle, 'yes');
    assert.equal(attempts, 2);
  });
  it('does not mistake an application error code on HTTP 400 for a transport failure', async () => {
    const {fetch, calls} = scriptedFetch([problem(400, 'network', 'bad inputs')]);
    const c = new Tandem({baseUrl: ORIGIN, accessToken: TOKEN, fetch, retries: 2, ...FAST});
    const err = await failure(c.me.get());
    assert.equal(err.status, 400);
    assert.equal(err.code, 'network'); // preserve the server's code, not its retry authority
    assert.equal(calls.length, 1);
  });
});
