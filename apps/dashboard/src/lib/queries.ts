// SPDX-License-Identifier: AGPL-3.0-only
// The reads several pages share.
import type { QueryClient } from '@tanstack/svelte-query';
import { api, unwrap } from './api/client.ts';

export const keys = {
  me: ['me'] as const,
  projects: ['projects'] as const,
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
  programs: ['programs'] as const,
  sent: ['sent'] as const,
  review: ['review'] as const,
  // The operator page. `me.operator` says whether asking is worth it; the routes refuse anyone else.
  opsHealth: ['ops', 'health'] as const,
  opsCoverage: ['ops', 'coverage'] as const,
  opsResearch: ['ops', 'research'] as const,
};

export const me = () => ({ queryKey: keys.me, queryFn: () => unwrap(api.GET('/api/v1/me')) });
export const programs = () => ({ queryKey: keys.programs, queryFn: () => unwrap(api.GET('/api/v1/programs')) });
/** The projects you sent to programs. */
export const sent = () => ({ queryKey: keys.sent, queryFn: () => unwrap(api.GET('/api/v1/submissions')) });
/** What waits for an answer in the programs you review for. */
export const queue = () => ({ queryKey: keys.review, queryFn: () => unwrap(api.GET('/api/v1/review')) });
export const projects = () => ({ queryKey: keys.projects, queryFn: () => unwrap(api.GET('/api/v1/projects')) });
/** This calendar month so far, which plan prices are spread over. The Overview's fuel tank and the Agents page share it. */
export function monthBreakdown(now = new Date()) {
  const from = new Date(now.getFullYear(), now.getMonth(), 1);
  const to = new Date(now.getFullYear(), now.getMonth() + 1, 1);
  return {
    queryKey: ['breakdown', from.getTime(), to.getTime()],
    queryFn: () => unwrap(api.GET('/api/v1/breakdown', { params: { query: { from: from.toISOString(), to: to.toISOString() } } })),
    staleTime: 60_000,
  };
}
export const methods = () => ({ queryKey: keys.methods, queryFn: () => unwrap(api.GET('/api/v1/auth/methods')) });

/** Only a path on this site, so a crafted link can't send a signed-in member elsewhere. */
export function safeNext(next: string | null): string {
  return next && next !== '/' && /^\/(?![/\\])/.test(next) ? next : '/dashboard';
}

/** What a new revision of the count can change. Everything else keeps what it has. */
const COUNTED = new Set<unknown>(['overview', 'time', 'days', 'evidence', 'analytics', 'breakdown', 'projects', 'leaderboard', 'devices', 'integrations']);

export function refreshCounted(client: QueryClient) {
  client.invalidateQueries({ predicate: (query) => COUNTED.has(query.queryKey[0]) });
  // An experiment reads a whole history, so it is only marked old and runs again when someone asks.
  client.invalidateQueries({ queryKey: ['experimental'], refetchType: 'none' });
}

export const toolLimits = () => ({
  queryKey: ['tool-limits'],
  queryFn: () => unwrap(api.GET('/api/v1/me/tool-limits')),
  staleTime: 60_000,
  refetchInterval: 300_000,
  retry: false,
});
