// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import { type CallOptions, Transport } from './transport.js';
import { SCOPES, type Scope } from './types.js';

const CONSENT_PATH = '/oauth/authorize';
const TOKEN_PATH = '/api/v1/oauth/token';
const REVOKE_PATH = '/api/v1/oauth/revoke';
const MAX_STATE = 512;

function base64url(bytes: Uint8Array): string {
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function randomBase64url(byteLength: number): string {
  return base64url(globalThis.crypto.getRandomValues(new Uint8Array(byteLength)));
}

/** A PKCE verifier (48 random bytes, 64 characters) and its S256 challenge. Keep the verifier secret. */
export interface Pkce {
  verifier: string;
  challenge: string;
  method: 'S256';
}

/** The S256 challenge for a verifier: base64url(SHA-256(verifier)), without padding (RFC 7636). */
export async function s256Challenge(verifier: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
  return base64url(new Uint8Array(digest));
}

export async function createPkce(): Promise<Pkce> {
  const verifier = randomBase64url(48);
  return { verifier, challenge: await s256Challenge(verifier), method: 'S256' };
}

/** An unguessable `state` value for the authorization request. Store it with the verifier and compare on return. */
export function createState(): string {
  return randomBase64url(32);
}

/** RFC 7636 verifiers are 43 to 128 unreserved characters. */
function assertVerifier(verifier: string): void {
  if (!/^[A-Za-z0-9\-._~]{43,128}$/.test(verifier)) {
    throw new TandemError({ code: 'invalid_argument', message: 'A PKCE verifier is 43 to 128 unreserved characters.' });
  }
}

/** Mirrors the server's rule: https, or http on 127.0.0.1 or [::1] only (not localhost), no fragment or userinfo. */
export function assertRedirectUri(raw: string): void {
  let url: URL;
  try {
    url = new URL(raw);
  } catch (cause) {
    throw new TandemError({ code: 'invalid_argument', message: 'redirectUri is not a URL.', cause });
  }
  const loopbackHttp = url.protocol === 'http:' && (url.hostname === '127.0.0.1' || url.hostname === '[::1]');
  if (!((url.protocol === 'https:' || loopbackHttp) && !url.hash && !url.username && !url.password) || raw.length > 500) {
    throw new TandemError({
      code: 'invalid_argument',
      message: 'redirectUri must be https, or http on 127.0.0.1 or [::1], with no fragment.',
    });
  }
}

function validateScopes(scopes: readonly string[]): Scope[] {
  const unique = [...new Set(scopes)];
  if (unique.length === 0) throw new TandemError({ code: 'invalid_argument', message: 'Ask for at least one scope.' });
  for (const scope of unique) {
    if (scope !== 'evidence:continuity' && !(SCOPES as readonly string[]).includes(scope)) {
      throw new TandemError({ code: 'invalid_argument', message: `Unknown scope: ${scope}.` });
    }
  }
  return unique as Scope[];
}

/** Compares without an early exit. Lengths are public, so a length mismatch returns false at once. */
export function constantTimeEquals(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

/** Client secrets must not run in a browser, where the page source would expose them. */
export function assertNotBrowser(): void {
  const g = globalThis as Record<string, unknown>;
  const inBrowser = typeof g['window'] !== 'undefined' || typeof g['document'] !== 'undefined' || typeof g['WorkerGlobalScope'] !== 'undefined';
  if (inBrowser) {
    throw new TandemError({
      code: 'browser_refused',
      message: 'clientSecret flows run only on a server. Use a PKCE public client in browsers and native apps.',
    });
  }
}

export interface AuthorizeInput {
  clientId: string;
  redirectUri: string;
  scopes: readonly Scope[];
  /** Supply your own only to test. Otherwise a random value is generated. */
  state?: string;
}

export interface AuthorizeResult {
  /** Send the user here. The Tandem dashboard shows the consent screen and sends them back to redirectUri. */
  url: string;
  /** Store with codeVerifier in the user's session. Compare it with the callback's `state`. */
  state: string;
  /** Store until the code exchange. Never send it to the browser. */
  codeVerifier: string;
  codeChallenge: string;
}

export interface ExchangeInput {
  clientId: string;
  code: string;
  redirectUri: string;
  codeVerifier: string;
  /** Server-side confidential apps only. Refused in browsers. */
  clientSecret?: string;
}

export interface RefreshInput {
  clientId: string;
  refreshToken: string;
  /** Server-side confidential apps only. Refused in browsers. */
  clientSecret?: string;
}

export interface TokenSet {
  accessToken: string;
  tokenType: 'Bearer';
  /** Seconds until accessToken expires. The server currently issues 1800. */
  expiresIn: number;
  expiresAt: Date;
  /**
   * Rotated on every refresh. The previous one stops working at once. Persist this one before doing anything
   * else with the response: reusing an old refresh token revokes the whole grant.
   */
  refreshToken: string;
  scope: string[];
}

function toTokenSet(body: unknown): TokenSet {
  const b = body as Record<string, unknown> | null;
  if (
    !b ||
    typeof b['access_token'] !== 'string' ||
    typeof b['refresh_token'] !== 'string' ||
    typeof b['expires_in'] !== 'number' ||
    typeof b['scope'] !== 'string'
  ) {
    throw new TandemError({ code: 'invalid_response', message: 'The token response was missing fields.' });
  }
  return {
    accessToken: b['access_token'],
    tokenType: 'Bearer',
    expiresIn: b['expires_in'],
    expiresAt: new Date(Date.now() + b['expires_in'] * 1000),
    refreshToken: b['refresh_token'],
    scope: b['scope'].split(' ').filter(Boolean),
  };
}

/**
 * Authorization code + PKCE (S256) and the token endpoints. Token, refresh and revoke are form-encoded, as the
 * server requires. They never retry: a retried exchange or refresh could replay a single-use credential.
 */
export class OAuth {
  readonly #transport: Transport;
  readonly #origin: string;

  constructor(transport: Transport) {
    this.#transport = transport;
    this.#origin = transport.origin;
  }

  /** Builds the consent URL. Start the flow here; the callback must carry back the same `state`. */
  async authorizeUrl(input: AuthorizeInput): Promise<AuthorizeResult> {
    assertRedirectUri(input.redirectUri);
    const scopes = validateScopes(input.scopes);
    const state = input.state ?? createState();
    if (state.length > MAX_STATE) throw new TandemError({ code: 'invalid_argument', message: 'state is too long.' });
    const pkce = await createPkce();
    const url = new URL(CONSENT_PATH, this.#origin);
    url.search = new URLSearchParams({
      client_id: input.clientId,
      redirect_uri: input.redirectUri,
      scope: scopes.join(' '),
      state,
      response_type: 'code',
      code_challenge: pkce.challenge,
      code_challenge_method: 'S256',
    }).toString();
    return { url: url.href, state, codeVerifier: pkce.verifier, codeChallenge: pkce.challenge };
  }

  /**
   * Reads the callback URL. Throws if the user declined (`access_denied`) or if `state` does not match what you
   * stored. Returns the code to pass to exchange().
   */
  parseCallback(callbackUrl: string | URL, expected: { state: string }): { code: string } {
    const url = new URL(callbackUrl);
    const error = url.searchParams.get('error');
    if (error) throw new TandemError({ code: error, message: 'The user did not approve access.' });
    const state = url.searchParams.get('state') ?? '';
    if (!constantTimeEquals(state, expected.state)) {
      throw new TandemError({ code: 'invalid_request', message: 'The state did not match. Start the flow again.' });
    }
    const code = url.searchParams.get('code');
    if (!code) throw new TandemError({ code: 'invalid_request', message: 'The callback had no code.' });
    return { code };
  }

  async exchange(input: ExchangeInput, call?: CallOptions): Promise<TokenSet> {
    assertVerifier(input.codeVerifier);
    if (input.clientSecret !== undefined) assertNotBrowser();
    const body = await this.#transport.send(
      {
        method: 'POST',
        path: TOKEN_PATH,
        bearer: false,
        retryable: false,
        form: {
          grant_type: 'authorization_code',
          client_id: input.clientId,
          code: input.code,
          redirect_uri: input.redirectUri,
          code_verifier: input.codeVerifier,
          client_secret: input.clientSecret,
        },
      },
      call,
    );
    return toTokenSet(body);
  }

  /** Returns a new access token and a new refresh token. Persist both; the old refresh token is now dead. */
  async refresh(input: RefreshInput, call?: CallOptions): Promise<TokenSet> {
    if (input.clientSecret !== undefined) assertNotBrowser();
    const body = await this.#transport.send(
      {
        method: 'POST',
        path: TOKEN_PATH,
        bearer: false,
        retryable: false,
        form: {
          grant_type: 'refresh_token',
          client_id: input.clientId,
          refresh_token: input.refreshToken,
          client_secret: input.clientSecret,
        },
      },
      call,
    );
    return toTokenSet(body);
  }

  /** Ends the whole grant behind this token, access and refresh alike. */
  async revoke(input: { clientId: string; token: string }, call?: CallOptions): Promise<void> {
    await this.#transport.send(
      {
        method: 'POST',
        path: REVOKE_PATH,
        bearer: false,
        retryable: false,
        expect: 'none',
        form: { token: input.token, client_id: input.clientId },
      },
      call,
    );
  }
}
