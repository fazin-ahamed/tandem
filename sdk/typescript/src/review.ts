// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import type { EvidenceRequest } from './types.js';

/** The identities the reviewer already has, rather than ones inferred from a reply. */
export interface ReviewPin {
  requestId: string;
  measurementId: string;
  projectId: string;
  revision: string;
}

export type ReviewState = 'ready' | 'awaiting_owner' | 'denied' | 'expired' | 'unknown';

export type PinnedEvidenceStatus = 'supported' | 'limited' | 'inconsistent' | 'unavailable' | 'unknown';

export interface ReviewSummary {
  pin: ReviewPin;
  state: ReviewState;
  evidenceStatus: PinnedEvidenceStatus;
  /** The pinned total, not an estimate from the sample. Null is unavailable, not zero. */
  pinnedSeconds: number | null;
  /** A newer member-wide ledger version exists, not proof this project changed. */
  superseded: boolean;
  /** Counts of sampled intervals. Selected-for-review is not a finding or a fraud rate. */
  sample: { totalIntervals: number; selectedIntervals: number; random: number; routineLongest?: number; selectedForReview: number } | null;
  /** Number of disclosed finding rows, not the number of invalid minutes, incidents, or people. */
  disclosedFindingRows: number | null;
}

const count = (n: unknown): n is number => typeof n === 'number' && Number.isSafeInteger(n) && n >= 0;
const sameId = (a: unknown, b: string) => typeof a === 'string' && a.toLowerCase() === b.toLowerCase();

/** Interpret a freshly authorized read, without caching private rows or scoring a person. */
export function makeReviewSummary(r: EvidenceRequest, pin: ReviewPin): ReviewSummary {
  if (!r || !sameId(r.id, pin.requestId) || !sameId(r.measurement_id, pin.measurementId) ||
      !sameId(r.project_id, pin.projectId) || r.summary?.revision !== pin.revision ||
      typeof r.summary.superseded !== 'boolean') {
    throw new TandemError({ code: 'invalid_response', message: 'The evidence response did not match the expected pin.' });
  }
  const state: ReviewState = r.status === 'ready' || r.status === 'awaiting_owner' ||
    r.status === 'denied' || r.status === 'expired' ? r.status : 'unknown';
  const c = r.coverage;
  const longest = c?.longest === undefined ? 0 : c.longest;
  // The baseline sample can be available while extras await, or outlive, approval.
  const sample = state !== 'denied' && state !== 'unknown' && c &&
    count(c.intervals_total) && count(c.intervals_sampled) && count(c.random) && count(c.risk) && count(longest) && longest <= 1 &&
    !(longest && c.risk) &&
    c.intervals_sampled <= c.intervals_total && c.random + c.risk + longest === c.intervals_sampled
      ? { totalIntervals: c.intervals_total, selectedIntervals: c.intervals_sampled, random: c.random, ...(longest ? { routineLongest: longest } : {}), selectedForReview: c.risk }
      : null;
  // The server grant and owner decision gate the actual GET. This client check is not authorization.
  const canShowCount = state === 'ready' && r.decision === 'approved' &&
    typeof r.approved_until === 'string' && Date.parse(r.approved_until) > Date.now() &&
    Array.isArray(r.extra) && r.extra.includes('findings') && Array.isArray(r.details?.findings);
  const summaryStatus = r.summary.status;
  const evidenceStatus: PinnedEvidenceStatus = summaryStatus === 'supported' || summaryStatus === 'limited' ||
    summaryStatus === 'inconsistent' || summaryStatus === 'unavailable' ? summaryStatus : 'unknown';
  const seconds = r.summary.total_seconds;
  return {
    pin: { requestId: pin.requestId, measurementId: pin.measurementId, projectId: pin.projectId, revision: pin.revision },
    state,
    evidenceStatus,
    pinnedSeconds: evidenceStatus !== 'unavailable' && evidenceStatus !== 'unknown' && count(seconds) ? seconds : null,
    superseded: r.summary.superseded,
    sample,
    disclosedFindingRows: canShowCount ? r.details!.findings!.length : null,
  };
}
