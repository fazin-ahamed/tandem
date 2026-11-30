// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { afterEach, describe, it } from 'node:test';
import { Tandem, TandemError, createPkce, createState, s256Challenge } from '../../src/index.js';
import { ORIGIN, json, problem, scriptedFetch } from '../helpers.js';

const CLIENT = '3f2b1c0d-9e8f-4a7b-8c6d-5e4f3a2b1c0d';
const REDIRECT = 'https://orchard.test/callback';
const VERIFIER = 'dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk'; // RFC 7636 appendix B

const tokenBody = {
  access_token: 'tnd_access_NEW',
  token_type: 'Bearer',
  expires_in: 1800,
  refresh_token: 'tnd_refresh_NEW',
  scope: 'time:read projects:read',
};

function form(body: string | undefined): URLSearchParams {
  return new URLSearchParams(body ?? '');
}

afterEach(() => {
  const g = globalThis as Record<string, unknown>;
  delete g['window'];
  delete g['document'];
});

describe('PKCE and state', () => {
  it('matches the RFC 7636 appendix B challenge', async () => {
    assert.equal(await s256Challenge(VERIFIER), 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM');
  });

  it('creates verifiers of 64 unreserved characters whose challenge is the S256 of the verifier', async () => {
    const pkce = await createPkce();
    assert.match(pkce.verifier, /^[A-Za-z0-9\-._~]{43,128}$/);
    assert.equal(pkce.method, 'S256');
    const expected = createHash('sha256').update(pkce.verifier).digest('base64url');
    assert.equal(pkce.challenge, expected);
  });

  it('creates unique, URL-safe state values', () => {
    const a = createState();
    const b = createState();
    assert.notEqual(a, b);
    assert.match(a, /^[A-Za-z0-9_-]{43}$/);
  });
});

describe('authorizeUrl', () => {
  it('builds the consent URL with PKCE S256, state and space-joined scopes', async () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    const result = await client.oauth.authorizeUrl({ clientId: CLIENT, redirectUri: REDIRECT, scopes: ['time:read', 'projects:read'] });
    const url = new URL(result.url);
    assert.equal(url.origin, ORIGIN);
    assert.equal(url.pathname, '/oauth/authorize');
    assert.equal(url.searchParams.get('client_id'), CLIENT);
    assert.equal(url.searchParams.get('scope'), 'time:read projects:read');
    assert.equal(url.searchParams.get('state'), result.state);
    assert.equal(url.searchParams.get('code_challenge_method'), 'S256');
    assert.equal(url.searchParams.get('response_type'), 'code');
    assert.equal(url.searchParams.get('code_challenge'), createHash('sha256').update(result.codeVerifier).digest('base64url'));
    assert.equal(url.searchParams.get('code_challenge'), result.codeChallenge);
  });

  it('refuses redirect URIs the server would refuse, and unknown scopes', async () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    const base = { clientId: CLIENT, scopes: ['time:read'] as const };
    for (const redirectUri of ['http://localhost:3000/cb', 'https://app.test/cb#frag', 'http://app.test/cb']) {
      await assert.rejects(client.oauth.authorizeUrl({ ...base, redirectUri }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_argument');
    }
    await assert.rejects(
      client.oauth.authorizeUrl({ clientId: CLIENT, redirectUri: REDIRECT, scopes: ['evidence:request' as 'time:read'] }),
      (e: unknown) => e instanceof TandemError && e.code === 'invalid_argument',
    );
    await assert.rejects(client.oauth.authorizeUrl({ clientId: CLIENT, redirectUri: REDIRECT, scopes: [] }), (e: unknown) => e instanceof TandemError);
  });

  it('accepts a loopback http redirect', async () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    await assert.doesNotReject(client.oauth.authorizeUrl({ clientId: CLIENT, redirectUri: 'http://127.0.0.1:53682/cb', scopes: ['time:read'] }));
  });
});

describe('parseCallback', () => {
  it('returns the code when state matches', () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    const { code } = client.oauth.parseCallback(`${REDIRECT}?code=abc&state=xyz`, { state: 'xyz' });
    assert.equal(code, 'abc');
  });

  it('refuses a mismatched state', () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    assert.throws(() => client.oauth.parseCallback(`${REDIRECT}?code=abc&state=other`, { state: 'xyz' }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_request');
  });

  it('surfaces a declined consent as access_denied', () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    assert.throws(() => client.oauth.parseCallback(`${REDIRECT}?error=access_denied&state=xyz`, { state: 'xyz' }), (e: unknown) => e instanceof TandemError && e.code === 'access_denied');
  });
});

describe('exchange', () => {
  it('posts a form-encoded authorization_code request with the verifier and returns the token set', async () => {
    const { fetch, calls } = scriptedFetch([json(200, tokenBody)]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    const tokens = await client.oauth.exchange({ clientId: CLIENT, code: 'code_1', redirectUri: REDIRECT, codeVerifier: VERIFIER });
    const call = calls[0];
    assert.equal(call?.method, 'POST');
    assert.equal(call?.url.pathname, '/api/v1/oauth/token');
    assert.equal(call?.headers.get('content-type'), 'application/x-www-form-urlencoded');
    assert.equal(call?.headers.get('authorization'), null);
    const body = form(call?.body);
    assert.equal(body.get('grant_type'), 'authorization_code');
    assert.equal(body.get('code_verifier'), VERIFIER);
    assert.equal(body.get('client_secret'), null, 'no secret is sent unless given');
    assert.equal(tokens.accessToken, 'tnd_access_NEW');
    assert.equal(tokens.refreshToken, 'tnd_refresh_NEW');
    assert.deepEqual(tokens.scope, ['time:read', 'projects:read']);
    assert.ok(tokens.expiresAt.getTime() > Date.now() + 1_700_000);
  });

  it('rejects a short verifier before sending anything', async () => {
    const { fetch, calls } = scriptedFetch([json(200, tokenBody)]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await assert.rejects(client.oauth.exchange({ clientId: CLIENT, code: 'c', redirectUri: REDIRECT, codeVerifier: 'short' }), (e: unknown) => e instanceof TandemError);
    assert.equal(calls.length, 0);
  });

  it('refuses a client secret in a browser', async () => {
    (globalThis as Record<string, unknown>)['window'] = {};
    const { fetch, calls } = scriptedFetch([json(200, tokenBody)]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await assert.rejects(
      client.oauth.exchange({ clientId: CLIENT, code: 'c', redirectUri: REDIRECT, codeVerifier: VERIFIER, clientSecret: 's' }),
      (e: unknown) => e instanceof TandemError && e.code === 'browser_refused',
    );
    assert.equal(calls.length, 0);
  });

  it('sends a client secret on a server', async () => {
    const { fetch, calls } = scriptedFetch([json(200, tokenBody)]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await client.oauth.exchange({ clientId: CLIENT, code: 'c', redirectUri: REDIRECT, codeVerifier: VERIFIER, clientSecret: 'shh' });
    assert.equal(form(calls[0]?.body).get('client_secret'), 'shh');
  });

  it('rejects a token response that is missing fields', async () => {
    const { fetch } = scriptedFetch([json(200, { access_token: 'x' })]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await assert.rejects(client.oauth.exchange({ clientId: CLIENT, code: 'c', redirectUri: REDIRECT, codeVerifier: VERIFIER }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_response');
  });

  it('maps an invalid_grant from a used code', async () => {
    const { fetch } = scriptedFetch([json(400, { error: 'invalid_grant' })]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await assert.rejects(client.oauth.exchange({ clientId: CLIENT, code: 'c', redirectUri: REDIRECT, codeVerifier: VERIFIER }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_grant' && e.status === 400);
  });
});

describe('refresh and revoke', () => {
  it('returns a rotated refresh token and posts the refresh grant', async () => {
    const { fetch, calls } = scriptedFetch([json(200, tokenBody)]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    const tokens = await client.oauth.refresh({ clientId: CLIENT, refreshToken: 'tnd_refresh_OLD' });
    const body = form(calls[0]?.body);
    assert.equal(body.get('grant_type'), 'refresh_token');
    assert.equal(body.get('refresh_token'), 'tnd_refresh_OLD');
    assert.equal(tokens.refreshToken, 'tnd_refresh_NEW');
  });

  it('reports reuse of an old refresh token as invalid_grant and never retries it', async () => {
    const { fetch, calls } = scriptedFetch([problem(503, 'unavailable', 'x'), json(400, { error: 'invalid_grant' })]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch, retryBaseDelayMs: 1 });
    await assert.rejects(client.oauth.refresh({ clientId: CLIENT, refreshToken: 'tnd_refresh_OLD' }), (e: unknown) => e instanceof TandemError && e.status === 503);
    assert.equal(calls.length, 1, 'refresh is not retried');
    await assert.rejects(client.oauth.refresh({ clientId: CLIENT, refreshToken: 'tnd_refresh_OLD' }), (e: unknown) => e instanceof TandemError && e.code === 'invalid_grant');
  });

  it('posts a revoke with the token and client id, and accepts 200', async () => {
    const { fetch, calls } = scriptedFetch([new Response(null, { status: 200 })]);
    const client = new Tandem({ baseUrl: ORIGIN, fetch });
    await client.oauth.revoke({ clientId: CLIENT, token: 'tnd_access_X' });
    assert.equal(calls[0]?.url.pathname, '/api/v1/oauth/revoke');
    assert.deepEqual(Object.fromEntries(form(calls[0]?.body)), { token: 'tnd_access_X', client_id: CLIENT });
  });
});
