// SPDX-License-Identifier: AGPL-3.0-only
// The reads several pages share.
import type { QueryClient } from '@tanstack/svelte-query';
import { api, unwrap } from './api/client.ts';

export const keys = {
  me: ['me'] as const,
  projects: ['projects'] as const,
  moves: ['attribution-moves'] as const,
  devices: ['devices'] as const,
  grants: ['grants'] as const,
  apps: ['apps'] as const,
  methods: ['methods'] as const,
  research: ['research'] as const,
  leaderboard: ['leaderboard'] as const,
  integrations: ['integrations'] as const,
  accessLog: ['access-log'] as const,
  evidenceRequests: ['evidence-requests'] as const,
  docs: ['docs'] as const,
  // The operator page. `me.operator` says whether asking is worth it; the routes refuse anyone else.
  opsHealth: ['ops', 'health'] as const,
  opsCoverage: ['ops', 'coverage'] as const,
  opsResearch: ['ops', 'research'] as const,
};

export const me = () => ({ queryKey: keys.me, queryFn: () => unwrap(api.GET('/api/v1/me')) });
export const projects = () => ({ queryKey: keys.projects, queryFn: () => unwrap(api.GET('/api/v1/projects')) });
export const methods = () => ({ queryKey: keys.methods, queryFn: () => unwrap(api.GET('/api/v1/auth/methods')) });

/** Only a path on this site, so a crafted link can't send a signed-in member elsewhere. */
export function safeNext(next: string | null): string {
  return next && /^\/(?![/\\])/.test(next) ? next : '/';
}

/** What a new revision of the count can change. Everything else keeps what it has. */
const COUNTED = new Set<unknown>(['overview', 'time', 'days', 'evidence', 'analytics', 'breakdown', 'projects', 'leaderboard', 'devices', 'integrations']);

export function refreshCounted(client: QueryClient) {
  client.invalidateQueries({ predicate: (query) => COUNTED.has(query.queryKey[0]) });
  // An experiment reads a whole history, so it is only marked old and runs again when someone asks.
  client.invalidateQueries({ queryKey: ['experimental'], refetchType: 'none' });
}
