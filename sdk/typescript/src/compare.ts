// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import type { Measurement } from './types.js';

/** Identifiers known to the reviewer before either GET. Not a saved evidence response. */
export interface MeasurementPin {
  measurementId: string;
  projectId: string;
  revision: string;
}

export type MeasurementComparison =
  | {state: 'comparable'; coverage: 'supported' | 'limited'; changeMilliseconds: number; displayedChangeSeconds: number}
  | {state: 'unavailable' | 'scope_mismatch' | 'inconsistent'; changeMilliseconds: null; displayedChangeSeconds: null};

function none(state: 'unavailable' | 'scope_mismatch' | 'inconsistent'): MeasurementComparison {
  return {state, changeMilliseconds: null, displayedChangeSeconds: null};
}

const nonempty = (v: unknown): v is string => typeof v === 'string' && v.trim().length > 0;
const count = (v: unknown): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0;
const usable = (v: string) => v === 'supported' || v === 'limited';
const sameId = (v: unknown, expected: string) => typeof v === 'string' && v.toLowerCase() === expected.toLowerCase();

function checkPin(m: Measurement, pin: MeasurementPin): void {
  if (!m || !sameId(m.id, pin.measurementId) || !sameId(m.project_id, pin.projectId) || m.revision !== pin.revision) {
    throw new TandemError({code: 'invalid_response', message: 'The measurement did not match the expected pin.'});
  }
}

function hasScope(m: Measurement): boolean {
  return Number.isSafeInteger(m.from_ms) && Number.isSafeInteger(m.to_ms) && m.to_ms > m.from_ms &&
    nonempty(m.policy_id) && nonempty(m.policy_digest) && nonempty(m.estimator_version) && nonempty(m.metric_definition);
}

/** Internal only. The caller has made both scoped reads with the same unchanged bearer on one server. */
export function compareAuthorizedMeasurements(
  beforePin: MeasurementPin, a: Measurement, afterPin: MeasurementPin, b: Measurement,
): MeasurementComparison {
  checkPin(a, beforePin);
  checkPin(b, afterPin);
  // GET is the authorization boundary. Also abstain if either response expired while awaiting the other.
  const now = Date.now();
  if (!hasScope(a) || !hasScope(b) || !(Date.parse(a.expires_at) > now) || !(Date.parse(b.expires_at) > now) ||
      a.provisional !== false || b.provisional !== false || !usable(a.status) || !usable(b.status) || !count(a.total_seconds) || !count(b.total_seconds) ||
      !count(a.total_milliseconds) || !count(b.total_milliseconds)) return none('unavailable');
  // Historical RFC 3339 display bounds are truncated to seconds. The stored millisecond columns are authoritative.
  if (!sameId(a.project_id, afterPin.projectId) || a.from_ms !== b.from_ms || a.to_ms !== b.to_ms ||
      a.policy_id !== b.policy_id || a.policy_digest !== b.policy_digest || a.estimator_version !== b.estimator_version ||
      a.metric_definition !== b.metric_definition) return none('scope_mismatch');
  if (a.total_milliseconds > a.to_ms-a.from_ms || b.total_milliseconds > b.to_ms-b.from_ms ||
      a.status !== b.status || Math.floor(a.total_milliseconds / 1000) !== a.total_seconds ||
      Math.floor(b.total_milliseconds / 1000) !== b.total_seconds ||
      (a.revision === b.revision && a.total_milliseconds !== b.total_milliseconds)) return none('inconsistent');
  return {state: 'comparable', coverage: a.status, changeMilliseconds: b.total_milliseconds - a.total_milliseconds,
    displayedChangeSeconds: b.total_seconds - a.total_seconds};
}

export type CreditOverlap =
  | {state:'unresolved'}
  | {state:'bounded'; sharedMinMs:number; sharedMaxMs:number; additionalMinMs:number; additionalMaxMs:number};

/** The program's own allocations from these pins, in whole milliseconds. */
export type Allocations = {beforeMs: number; afterMs: number};

/** Bounds for two allocations of one exclusive human-time measure.
 * Never sum pairwise answers to infer a bound on a third allocation. */
export function overlapAuthorizedMeasurements(
  before:MeasurementPin, a:Measurement, after:MeasurementPin, b:Measurement, allocated?:Allocations
): CreditOverlap {
  checkPin(a,before);
  checkPin(b,after);
  const now=Date.now();
  const valid=(m:Measurement)=>hasScope(m) && m.from_ms>=0 && m.provisional===false &&
    m.status==='supported' && m.metric_definition==='human_productive_time_estimate' && Date.parse(m.expires_at)>now && count(m.total_milliseconds) &&
    m.total_milliseconds<=m.to_ms-m.from_ms && Math.floor(m.total_milliseconds/1000)===m.total_seconds;
  if (!valid(a)||!valid(b)||!sameId(a.project_id,after.projectId)||a.revision!==b.revision||
      a.policy_id!==b.policy_id||a.policy_digest!==b.policy_digest||a.estimator_version!==b.estimator_version||
      a.metric_definition!==b.metric_definition||!nonempty(a.input_digest)||a.input_digest!==b.input_digest||
      !count(a.input_cutoff_ms)||a.input_cutoff_ms!==b.input_cutoff_ms ||
      (sameId(a.id,b.id) && (a.from_ms!==b.from_ms || a.to_ms!==b.to_ms || a.total_milliseconds!==b.total_milliseconds)))
    return {state:'unresolved'};
  const common=Math.max(0,Math.min(a.to_ms,b.to_ms)-Math.max(a.from_ms,b.from_ms));
  const lo=Math.max(0,a.total_milliseconds-(a.to_ms-a.from_ms-common),b.total_milliseconds-(b.to_ms-b.from_ms-common));
  const hi=Math.min(a.total_milliseconds,b.total_milliseconds,common);
  if (lo > hi) return {state:'unresolved'};
  const ka = allocated === undefined ? a.total_milliseconds : allocated?.beforeMs;
  const kb = allocated === undefined ? b.total_milliseconds : allocated?.afterMs;
  if (!count(ka) || !count(kb) || ka > a.total_milliseconds || kb > b.total_milliseconds) return {state:'unresolved'};
  const sharedMinMs = Math.max(0, lo - (a.total_milliseconds - ka) - (b.total_milliseconds - kb));
  const sharedMaxMs = Math.min(ka, kb, hi);
  return {state:'bounded', sharedMinMs, sharedMaxMs, additionalMinMs:kb-sharedMaxMs, additionalMaxMs:kb-sharedMinMs};
}
