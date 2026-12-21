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
  summary: { total_seconds?: number | null; status: string; revision: string; from: string };
};

type Badge = { label: string; tone: string; hint: string; showsExpiry?: boolean };

const STANDARD = 'The app can request the pinned figure and its status, a breakdown of what counted, and a small sample of time intervals.';
const EXPIRED: Badge = { label: 'Extra access expired', tone: 'is-quiet', hint: STANDARD + ' Extra fields are no longer available through this approval.' };
const UNKNOWN: Badge = { label: 'Status unavailable', tone: 'is-quiet', hint: 'Check the access log for recorded reads.' };

export function requestBadge(request: Pick<EvidenceRequest, 'status' | 'extra' | 'approved_until'>, now = Date.now()): Badge {
  switch (request.status) {
    case 'awaiting_owner':
      return { label: 'Extra details pending', tone: 'is-warn', hint: STANDARD + ' Extra details need your approval.' };
    case 'ready':
      if (!request.extra.length) return { label: 'Standard evidence', tone: 'is-quiet', hint: STANDARD + ' No extra access was requested.' };
      if (!request.approved_until || !Number.isFinite(Date.parse(request.approved_until))) return UNKNOWN;
      if (Date.parse(request.approved_until) <= now) return EXPIRED;
      return { label: 'Extra details approved', tone: 'is-good', hint: 'The app can request the approved fields until the time shown.', showsExpiry: true };
    case 'denied':
      return { label: 'Not shared', tone: 'is-quiet', hint: 'New reads of the breakdown, sample, and extra details are closed for this request. Earlier copies are not erased.' };
    case 'expired':
      return EXPIRED;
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
  const hours = request.summary.total_seconds == null ? 'no usable figure' : duration(request.summary.total_seconds);
  const asked = request.extra.length ? `It asks for ${extraLabel(request.extra)}.` : 'No extra details requested.';
  return `${hours}, status ${request.summary.status}. ${asked}`;
}
