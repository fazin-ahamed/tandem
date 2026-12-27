// SPDX-License-Identifier: AGPL-3.0-only
// An auditor's evidence request, said in words the member can decide on. The server sends closed codes only, so
// every string here is chosen from a list, never built from what an app wrote.
import { duration } from './format.ts';

export type EvidenceRequest = {
  id: string;
  app_name?: string | null;
  purpose: string;
  extra: string[];
  status: string;
  created_at: string;
  approved_until?: string | null;
  interval_from_ms?: number | null;
  interval_to_ms?: number | null;
  required_direct_ms?: number | null;
  summary: { total_seconds?: number | null; status: string; revision: string; from: string };
};

type Badge = { label: string; tone: string; hint: string; showsExpiry?: boolean };

const STANDARD = 'The app can request the pinned figure and its status, a breakdown of what counted, and a small sample of time intervals.';
const EXPIRED: Badge = { label: 'Extra access expired', tone: 'is-quiet', hint: STANDARD + ' Extra fields are no longer available through this approval.' };
const UNKNOWN: Badge = { label: 'Status unavailable', tone: 'is-quiet', hint: 'Check the access log for recorded reads.' };

export function requestBadge(request: Pick<EvidenceRequest, 'status' | 'extra' | 'approved_until' | 'interval_from_ms' | 'interval_to_ms'>, now = Date.now()): Badge {
  if (request.extra.length === 1 && request.extra[0] === 'answer') {
    const closed: Badge = {label: 'Not shared', tone: 'is-quiet', hint: 'No answer is available through this request. Your hours stay unchanged.'};
    if (request.status === 'awaiting_owner') return { label: 'Your choice', tone: 'is-quiet', hint: 'This shares only “established” or “unresolved”. Declining leaves your hours unchanged.' };
    if (request.status === 'denied' || request.status === 'expired') return closed;
    if (request.status !== 'ready' || !request.approved_until || !Number.isFinite(Date.parse(request.approved_until))) return UNKNOWN;
    if (Date.parse(request.approved_until) <= now) return closed;
    return {label: 'Answer approved', tone: 'is-good', showsExpiry: true, hint: 'This request shares no intervals, sample, devices or findings.'};
  }
  const scoped = request.interval_from_ms != null && request.interval_to_ms != null;
  const expired = scoped ? { ...EXPIRED, hint: 'The app can no longer read the requested intervals through this approval.' } : EXPIRED;
  switch (request.status) {
    case 'awaiting_owner':
      return { label: 'Extra details pending', tone: 'is-warn', hint: scoped ? 'No intervals are shared before approval.' : STANDARD + ' Extra details need your approval.' };
    case 'ready':
      if (!request.extra.length) return { label: 'Standard evidence', tone: 'is-quiet', hint: STANDARD + ' No extra access was requested.' };
      if (!request.approved_until || !Number.isFinite(Date.parse(request.approved_until))) return UNKNOWN;
      if (Date.parse(request.approved_until) <= now) return expired;
      return { label: 'Extra details approved', tone: 'is-good', hint: 'The app can request the approved fields until the time shown.', showsExpiry: true };
    case 'denied':
      return { label: 'Not shared', tone: 'is-quiet', hint: scoped ? 'This request shares no intervals. Earlier copies are not erased.' : 'New reads of the breakdown, sample, and extra details are closed for this request. Earlier copies are not erased.' };
    case 'expired':
      return expired;
    default:
      return UNKNOWN;
  }
}

const PURPOSES: Record<string, string> = {
  verification: 'wants to check a figure it pinned',
  dispute: 'is checking a figure you or it disputed',
  audit: 'is auditing a figure it pinned',
};

export const purposeLabel = (purpose: string): string => PURPOSES[purpose] ?? 'wants to see a figure it pinned';

const EXTRA: Record<string, string> = {
  intervals: 'every stretch of time that counted',
  devices: 'which of your computers reported',
  findings: 'what the ledger found unusual',
};

/** What the app asks to see beyond the one number and the sample it always gets. */
export function extraLabel(extra: string[]): string {
  return extra.map((e) => EXTRA[e] ?? 'more detail').join(', ');
}

/** One line saying what is on the table, so approving isn't a blind choice. */
export function requestLine(request: EvidenceRequest): string {
  if (request.required_direct_ms != null) {
    const ms = request.required_direct_ms;
    const amount = ms % 60_000 === 0 ? duration(ms / 1000) : `${ms / 1000} seconds`;
    return `Does supported direct time reach ${amount}? Estimates are excluded. Only the answer is shared here. Declining leaves your hours and existing permissions unchanged.`;
  }
  const hours = request.summary.total_seconds == null ? 'no usable figure' : duration(request.summary.total_seconds);
  if (request.interval_from_ms != null && request.interval_to_ms != null) {
    return `${hours}, status ${request.summary.status}. It asks for intervals within the disputed window only.`;
  }
  const asked = request.extra.length ? `It asks for ${extraLabel(request.extra)}.` : 'No extra details requested.';
  return `${hours}, status ${request.summary.status}. ${asked}`;
}
