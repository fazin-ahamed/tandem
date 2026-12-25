// SPDX-License-Identifier: AGPL-3.0-only
// The typed API client, generated from the server's own OpenAPI document (`pnpm api`).
import createClient from 'openapi-fetch';
import type { components, paths } from './schema.d.ts';

export type Schemas = components['schemas'];

export const api = createClient<paths>({ baseUrl: '', credentials: 'same-origin' });

/** An API refusal, carrying the server's stable code and plain sentence. */
export class ApiError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string, detail: string, readonly retryAfterSeconds = 0) {
    super(detail);
    this.status = status;
    this.code = code;
  }
}

type Result<T> = { data?: T; error?: unknown; response: Response };

/** The data from a call, or an ApiError made from its problem+json body. */
export async function unwrap<T>(call: Promise<Result<T>>): Promise<T> {
  let result: Result<T>;
  try {
    result = await call;
  } catch {
    throw new ApiError(0, 'offline', "Couldn't reach Tandem. Check your connection and try again.");
  }
  if (result.response.ok) return result.data as T;
  const problem = (result.error ?? {}) as { code?: string; detail?: string; error?: string };
  throw new ApiError(
    result.response.status,
    problem.code ?? problem.error ?? 'error',
    problem.detail ?? 'Something went wrong. Try again shortly.',
    Number(result.response.headers.get('Retry-After')) || 0,
  );
}

// Retry reads only. A shared network can exhaust a bucket even when each dashboard is idle.
export function retryRead(attempt: number, error: unknown) {
  if (attempt >= 2) return false;
  if (!(error instanceof ApiError)) return true;
  if (error.status === 429 || error.status === 503) return error.retryAfterSeconds <= 60;
  return !error.status || error.status >= 500;
}

export function readDelay(attempt: number, error: unknown) {
  const backoff = Math.min(1000 * 2 ** attempt, 30_000);
  if (!(error instanceof ApiError) || (error.status !== 429 && error.status !== 503)) return backoff;
  return Math.max(backoff, error.retryAfterSeconds * 1000) + Math.random() * backoff;
}
