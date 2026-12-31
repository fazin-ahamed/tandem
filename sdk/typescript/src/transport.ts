// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';

export type FetchLike = (input: URL, init: RequestInit) => Promise<Response>;

export interface TransportOptions {
  /** Origin of the Tandem server, for example https://tandem.example or http://127.0.0.1:8080. */
  baseUrl: string;
  /** Per attempt. Default 10 000 ms. */
  timeoutMs?: number;
  /** Extra attempts for retryable requests only. Default 2. Max 5. */
  retries?: number;
  /** Base for exponential backoff with jitter. Default 250 ms. */
  retryBaseDelayMs?: number;
  /** A Retry-After longer than this is not waited for; the error is thrown instead. Default 30 000 ms. */
  maxRetryAfterMs?: number;
  fetch?: FetchLike;
  userAgent?: string;
}

export interface CallOptions {
  signal?: AbortSignal;
  timeoutMs?: number;
}

export interface RequestSpec {
  /** Multi-read operations must not send a retry under a different user's token. */
  assertSameGrant?: () => void;
  method: 'GET' | 'POST' | 'DELETE';
  path: string;
  query?: Record<string, string>;
  json?: unknown;
  form?: Record<string, string | undefined>;
  /** Send `Authorization: Bearer <access token>`. Default true. OAuth endpoints set this to false. */
  bearer?: boolean;
  idempotencyKey?: string;
  /**
   * Whether a failed attempt may be sent again. True for GET, and for POST only with an idempotency key.
   * Token exchange, refresh and revoke are always false.
   */
  retryable: boolean;
  /** `none` for 204 or empty responses. */
  expect?: 'json' | 'none';
}

const LOCAL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]']);
const RETRY_STATUS = new Set([429, 502, 503, 504]);
const MAX_RETRIES = 5;

/** Accepts an origin only: https, or http to this computer. Rejects credentials, paths, queries and fragments. */
export function parseBaseUrl(raw: string): URL {
  let url: URL;
  try {
    url = new URL(raw);
  } catch (cause) {
    throw new TandemError({ code: 'invalid_argument', message: 'baseUrl must be an absolute URL.', cause });
  }
  if (url.username || url.password || url.search || url.hash || (url.pathname !== '/' && url.pathname !== '')) {
    throw new TandemError({ code: 'invalid_argument', message: 'baseUrl must be an origin with no path, query or credentials.' });
  }
  const local = LOCAL_HOSTS.has(url.hostname);
  if (url.protocol !== 'https:' && !(url.protocol === 'http:' && local)) {
    throw new TandemError({ code: 'insecure_base_url', message: 'baseUrl must use https, except http on localhost, 127.0.0.1 or [::1].' });
  }
  return new URL(url.origin);
}

function parseRetryAfter(value: string | null): number | undefined {
  if (value === null) return undefined;
  if (/^\d+$/.test(value)) return Number(value);
  const at = Date.parse(value);
  return Number.isNaN(at) ? undefined : Math.max(0, Math.ceil((at - Date.now()) / 1000));
}

function isRetryable(error: TandemError): boolean {
  // After HTTP headers, status governs retryability, not a server-chosen problem code.
  return error.status !== undefined ? RETRY_STATUS.has(error.status) : error.code === 'network' || error.code === 'timeout';
}

function sleep(ms: number, signal: AbortSignal | undefined): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(new TandemError({ code: 'aborted', message: 'Request aborted.' }));
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(new TandemError({ code: 'aborted', message: 'Request aborted.' }));
    };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

/**
 * The one place requests leave the SDK. It never follows redirects (so Authorization cannot be forwarded to a
 * second host), applies a timeout to every attempt, and retries only what the spec marks retryable.
 */
export class Transport {
  readonly #origin: URL;
  readonly #fetch: FetchLike;
  readonly #timeoutMs: number;
  readonly #retries: number;
  readonly #retryBaseDelayMs: number;
  readonly #maxRetryAfterMs: number;
  readonly #userAgent: string;
  readonly #token: () => string | undefined;
  readonly #epoch: () => number;

  constructor(options: TransportOptions, token: () => string | undefined, epoch: () => number = () => 0) {
    this.#origin = parseBaseUrl(options.baseUrl);
    this.#fetch = options.fetch ?? ((input, init) => fetch(input, init));
    this.#timeoutMs = options.timeoutMs ?? 10_000;
    this.#retries = Math.min(Math.max(options.retries ?? 2, 0), MAX_RETRIES);
    this.#retryBaseDelayMs = options.retryBaseDelayMs ?? 250;
    this.#maxRetryAfterMs = options.maxRetryAfterMs ?? 30_000;
    this.#userAgent = options.userAgent ?? 'tandem-sdk/0.1.0';
    this.#token = token;
    this.#epoch = epoch;
  }

  get origin(): string {
    return this.#origin.origin;
  }

  async send(spec: RequestSpec, call: CallOptions = {}): Promise<unknown> {
    const attempts = spec.retryable ? 1 + this.#retries : 1;
    const epoch = this.#epoch(), token = this.#token();
    const assertCurrent = () => {
      if (spec.bearer !== false && (epoch !== this.#epoch() || token !== this.#token())) {
        throw new TandemError({ code: 'authorization_changed', message: 'The access token changed. Start a new request.' });
      }
      spec.assertSameGrant?.();
    };
    for (let attempt = 1; ; attempt++) {
      assertCurrent();
      try {
        const result = await this.#once(spec, call);
        assertCurrent();
        return result;
      } catch (error) {
        assertCurrent();
        if (!(error instanceof TandemError) || attempt >= attempts || !isRetryable(error)) throw error;
        const waitMs =
          error.retryAfterSeconds !== undefined
            ? error.retryAfterSeconds * 1000
            : Math.min(4000, this.#retryBaseDelayMs * 2 ** (attempt - 1)) * (0.5 + Math.random() / 2);
        if (waitMs > this.#maxRetryAfterMs) throw error;
        await sleep(waitMs, call.signal);
      }
    }
  }

  async #once(spec: RequestSpec, call: CallOptions): Promise<unknown> {
    const url = new URL(spec.path, this.#origin);
    for (const [name, value] of Object.entries(spec.query ?? {})) url.searchParams.set(name, value);

    const headers = new Headers({ accept: 'application/json', 'user-agent': this.#userAgent });
    if (spec.bearer !== false) {
      const token = this.#token();
      if (!token) throw new TandemError({ code: 'no_access_token', message: 'This call needs an access token.' });
      headers.set('authorization', `Bearer ${token}`);
    }
    let body: string | URLSearchParams | undefined;
    if (spec.form) {
      const form = new URLSearchParams();
      for (const [name, value] of Object.entries(spec.form)) if (value !== undefined) form.set(name, value);
      body = form;
      headers.set('content-type', 'application/x-www-form-urlencoded');
    } else if (spec.json !== undefined) {
      body = JSON.stringify(spec.json);
      headers.set('content-type', 'application/json');
    }
    if (spec.idempotencyKey !== undefined) headers.set('idempotency-key', spec.idempotencyKey);

    const timeout = AbortSignal.timeout(call.timeoutMs ?? this.#timeoutMs);
    const signal = call.signal ? AbortSignal.any([call.signal, timeout]) : timeout;

    const transferError = (cause: unknown) => {
      if (call.signal?.aborted) return new TandemError({ code: 'aborted', message: 'Request aborted.', cause });
      if (timeout.aborted) return new TandemError({ code: 'timeout', message: `No response within ${call.timeoutMs ?? this.#timeoutMs} ms.`, cause });
      return new TandemError({ code: 'network', message: 'Could not complete the transfer from the Tandem server.', cause });
    };
    let response: Response;
    try {
      response = await this.#fetch(url, { method: spec.method, headers, body, redirect: 'manual', signal,
        ...(spec.assertSameGrant ? {cache: 'no-store' as const, credentials: 'omit' as const} : {}) });
    } catch (cause) {
      throw transferError(cause);
    }

    // Browsers report a refused redirect as an opaque response with status 0. Either way, nothing is followed.
    if (response.type === 'opaqueredirect' || response.status === 0 || (response.status >= 300 && response.status < 400)) {
      await response.body?.cancel();
      throw new TandemError({ code: 'redirect_refused', status: response.status, message: 'The server redirected. The SDK does not follow redirects.' });
    }

    const requestId = response.headers.get('x-request-id') ?? undefined;
    // Fetch resolves after headers; the attempt deadline still covers the body.
    const readText = async () => {
      try { return await response.text(); }
      catch (cause) { throw transferError(cause); }
    };
    if (!response.ok) {
      const retryAfterSeconds = parseRetryAfter(response.headers.get('retry-after'));
      let text: string | undefined;
      try {
        text = await response.text();
      } catch (cause) {
        // A caller cancellation is terminal. Otherwise we already know the HTTP
        // outcome: a missing diagnostic body cannot invalidate its status or backoff.
        if (call.signal?.aborted) throw transferError(cause);
      }
      let parsed: Record<string, unknown> | undefined;
      if (text !== undefined) {
        try { parsed = JSON.parse(text) as Record<string, unknown>; }
        catch { /* Fall through to the bounded, header-only HTTP error. */ }
      }
      const code =
        typeof parsed?.['code'] === 'string' ? parsed['code'] : typeof parsed?.['error'] === 'string' ? parsed['error'] : response.status === 429 ? 'rate_limited' : 'http_error';
      const detail = typeof parsed?.['detail'] === 'string' ? parsed['detail'].slice(0, 300) : `HTTP ${response.status}`;
      throw new TandemError({
        code,
        status: response.status,
        message: detail,
        requestId,
        retryAfterSeconds,
      });
    }

    if (spec.expect === 'none' || response.status === 204) {
      await response.body?.cancel();
      return undefined;
    }
    if (!(response.headers.get('content-type') ?? '').includes('json')) {
      throw new TandemError({ code: 'invalid_response', status: response.status, requestId, message: 'Expected a JSON response.' });
    }
    const text = await readText();
    try {
      return JSON.parse(text) as unknown;
    } catch (cause) {
      throw new TandemError({ code: 'invalid_response', status: response.status, requestId, message: 'The response was not valid JSON.', cause });
    }
  }
}
