// SPDX-License-Identifier: AGPL-3.0-only
import { trackT3 } from './t3-interactions.js';

// Only the top-level production desktop frontend. No shell access or T3 API calls.
export function connect(port: number, capability: string) {
  if (window.top !== window || location.origin !== 't3code://app') return;
  const post = (body = '') => fetch('http://127.0.0.1:' + port + '/t3/recovery', {
    method: 'POST', credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error',
    cache: 'no-store', signal: AbortSignal.timeout(1000), body: capability + body,
  });
  trackT3(async request => {
    // Check the grant for each burst. A stale frontend cannot send new samples after opt-out.
    if (!request.finish && (await post()).status !== 204) return null;
    const response = await post(JSON.stringify(request));
    return response.ok ? response.json() : null;
  }, true);
}
