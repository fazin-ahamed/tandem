// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import type { EvidenceRequest, Measurement } from './types.js';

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

/** Independent, disjoint evidence for one pin. Sampling labels cannot establish support or contradiction. */
export interface DecisionInterval {
  pin: ReviewPin;
  startMs: number;
  endMs: number;
  weightedMs: number;
  basis: 'supported' | 'routine_sample' | 'limited' | 'independent_contradiction';
  authorized: boolean;
}

export type ReviewDecision =
  | { action: 'abstain' }
  | { action: 'satisfied'; source: 'program_evidence'; supportedMs: number }
  | { action: 'inspect'; source: 'program_evidence'; supportedMs: number; startMs: number; endMs: number };

/** A local decision aid. Never fetches evidence or substitutes a newer sample. */
export function reviewDecision(review: ReviewSummary,
  measurement: Pick<Measurement, 'id' | 'project_id' | 'revision' | 'total_milliseconds' | 'from_ms' | 'to_ms' | 'expires_at' | 'provisional'>,
  requiredMs: number, intervals: readonly DecisionInterval[]): ReviewDecision {
  const abstain = { action: 'abstain' } as const;
  const { pin } = review;
  if (review.state !== 'ready' || !['supported','limited','inconsistent'].includes(review.evidenceStatus) || !count(requiredMs) || requiredMs===0 || review.pinnedSeconds === null ||
      !sameId(measurement.id, pin.measurementId) || !sameId(measurement.project_id, pin.projectId) ||
      measurement.revision !== pin.revision || measurement.provisional !== false || !(Date.parse(measurement.expires_at) > Date.now()) ||
      !count(measurement.from_ms) || !count(measurement.to_ms) || measurement.from_ms >= measurement.to_ms ||
      !count(measurement.total_milliseconds) || measurement.total_milliseconds > measurement.to_ms - measurement.from_ms ||
      Math.floor(measurement.total_milliseconds / 1000) !== review.pinnedSeconds) return abstain;
  let supportedMs = 0, previousEnd = measurement.from_ms, totalMs = 0;
  const candidates: DecisionInterval[] = [];
  for (const row of [...intervals].sort((a, b) => a.startMs - b.startMs)) {
    if (row.authorized !== true) continue;
    if (!sameId(row.pin.measurementId, pin.measurementId) || !sameId(row.pin.requestId, pin.requestId) ||
        !sameId(row.pin.projectId, pin.projectId) || row.pin.revision !== pin.revision ||
        !count(row.startMs) || !count(row.endMs) || row.startMs < previousEnd || row.endMs <= row.startMs || row.endMs > measurement.to_ms ||
        !count(row.weightedMs) || row.weightedMs > row.endMs - row.startMs) return abstain;
    previousEnd = row.endMs;
    totalMs += row.weightedMs;
    if (!count(totalMs) || totalMs > measurement.total_milliseconds) return abstain;
    if (row.basis === 'supported') supportedMs += row.weightedMs;
    if (row.basis === 'independent_contradiction') candidates.push(row);
  }
  if (supportedMs >= requiredMs) return { action: 'satisfied', source:'program_evidence', supportedMs };
  const sufficient = candidates.filter(row => row.weightedMs >= requiredMs - supportedMs);
  const smallest = sufficient.sort((a,b) => (a.endMs - a.startMs) - (b.endMs - b.startMs))[0];
  return smallest ? { action: 'inspect', source:'program_evidence', supportedMs, startMs: smallest.startMs, endMs: smallest.endMs } : abstain;
}
