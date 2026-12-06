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

const STATUS: Record<string, { label: string; tone: string; hint: string }> = {
  awaiting_owner: {
    label: 'Waiting for you',
    tone: 'is-warn',
    hint: 'Nothing beyond the pinned number has been shown yet.',
  },
  ready: { label: 'Approved', tone: 'is-good', hint: 'The app can read the approved evidence now.' },
  denied: { label: 'Denied', tone: 'is-bad', hint: 'The app keeps only the figure it pinned.' },
  expired: { label: 'Run out', tone: 'is-quiet', hint: 'The approval ended, so the extra evidence is closed again.' },
  unknown: { label: 'Open', tone: 'is-quiet', hint: 'Only the pinned number and its status have been shown.' },
};

export const requestBadge = (status: string) => STATUS[status] ?? STATUS.unknown;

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
  const asked = request.extra.length ? `It asks for ${extraLabel(request.extra)}.` : 'It asks for nothing beyond that.';
  return `${hours}, status ${request.summary.status}. ${asked}`;
}
