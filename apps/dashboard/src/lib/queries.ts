// SPDX-License-Identifier: AGPL-3.0-only
// The reads several pages share.
import { api, unwrap } from './api/client.ts';

export const keys = {
  me: ['me'] as const,
  projects: ['projects'] as const,
  devices: ['devices'] as const,
  grants: ['grants'] as const,
  apps: ['apps'] as const,
};

export const me = () => ({ queryKey: keys.me, queryFn: () => unwrap(api.GET('/api/v1/me')) });
export const projects = () => ({ queryKey: keys.projects, queryFn: () => unwrap(api.GET('/api/v1/projects')) });

/** Only a path on this site, so a crafted link can't send a signed-in member elsewhere. */
export function safeNext(next: string | null): string {
  return next && /^\/(?![/\\])/.test(next) ? next : '/';
}
