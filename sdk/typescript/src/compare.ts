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
  if (a.status !== b.status || Math.floor(a.total_milliseconds / 1000) !== a.total_seconds ||
      Math.floor(b.total_milliseconds / 1000) !== b.total_seconds ||
      (a.revision === b.revision && a.total_milliseconds !== b.total_milliseconds)) return none('inconsistent');
  return {state: 'comparable', coverage: a.status, changeMilliseconds: b.total_milliseconds - a.total_milliseconds,
    displayedChangeSeconds: b.total_seconds - a.total_seconds};
}
