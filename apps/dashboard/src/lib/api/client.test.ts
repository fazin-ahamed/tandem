// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from 'vitest';
import { ApiError, readDelay, retryRead, unwrap } from './client.ts';

it('respects shared-network backoff without retrying authorization failures or delaying indefinitely', async () => {
  const response = new Response(null, { status: 429, headers: { 'Retry-After': '7' } });
  const error = await unwrap(Promise.resolve({ response })).catch(e => e);
  expect(error).toBeInstanceOf(ApiError);
  expect(retryRead(0, error)).toBe(true);
  expect(readDelay(0, error)).toBeGreaterThanOrEqual(7000);
  expect(readDelay(0, error)).toBeLessThan(8000);
  expect(retryRead(2, error)).toBe(false);
  expect(retryRead(0, new ApiError(429, 'limited', '', 300))).toBe(false);
  expect(retryRead(0, new ApiError(403, 'forbidden', ''))).toBe(false);
  const busy = new ApiError(503, 'busy', '', 2);
  expect(retryRead(0, busy)).toBe(true);
  expect(readDelay(0, busy)).toBeGreaterThanOrEqual(2000);
});
