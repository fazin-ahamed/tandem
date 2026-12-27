// SPDX-License-Identifier: AGPL-3.0-only
import { overlapAuthorizedMeasurements, type MeasurementPin } from './compare.js';
import type { Measurement } from './types.js';

/** Exact full allocation from the program's records, or full amount proposed.
 * Partial, unverified or unknown allocations do not qualify for this calculation. */
export interface FullClaimPin extends MeasurementPin {
  allocatedMs: number;
}

/** Advisory only. No grant, reservation or finding. */
export type JointDecision = 'established' | 'not_enough_new' | 'unresolved';

export const MAX_CLAIMS = 10;
type Amount = Pick<Measurement, 'from_ms' | 'to_ms' | 'total_milliseconds'>;
type Bounds = readonly [min: number, max: number];

/** Internal. Last window is the proposal. No schedule is inferred or retained. */
export function jointBounds(rows: readonly Amount[]): Bounds | undefined {
  if (rows.length < 1 || rows.length > MAX_CLAIMS) return;
  const times = new Set<number>();
  for (const {from_ms: a, to_ms: b, total_milliseconds: y} of rows) {
    if (![a,b,y].every(x => Number.isSafeInteger(x) && x >= 0) || a >= b || y > b-a) return;
    times.add(a); times.add(b);
  }
  // S is cumulative exclusive credit. An edge i -> j of weight w means S[j]-S[i] <= w.
  // All paths use integer capacities. BigInt keeps intermediate sums exact even
  // at the limits of the supported UTC millisecond range.
  const t = [...times].sort((a,b) => a-b);
  const n = t.length;
  const infinity = 1n << 80n;
  const d = Array.from({length:n}, (_,i) => Array.from({length:n}, (_,j) =>
    i === j ? 0n : j === i+1 ? BigInt(t[j]!-t[i]!) : j === i-1 ? 0n : infinity));
  for (const {from_ms, to_ms, total_milliseconds} of rows) {
    const l = t.indexOf(from_ms), r = t.indexOf(to_ms), y = BigInt(total_milliseconds);
    if (d[l]![r]! > y) d[l]![r] = y;
    if (d[r]![l]! > -y) d[r]![l] = -y;
  }
  for (let k=0; k<n; k++) {
    for (let i=0; i<n; i++) {
      if (d[i]![k] === infinity) continue;
      for (let j=0; j<n; j++) {
        if (d[k]![j] === infinity) continue;
        const via = d[i]![k]! + d[k]![j]!;
        if (d[i]![j]! > via) d[i]![j] = via;
      }
      if (d[i]![i]! < 0n) return; // No common account clock fits these totals.
    }
  }

  const proposal = rows.at(-1)!;
  const prior = rows.slice(0,-1);
  const starts: number[] = [], ends: number[] = [];
  let uncovered = false;
  for (let i=0; i<n; i++) {
    const now = proposal.from_ms <= t[i]! && t[i]! < proposal.to_ms &&
      !prior.some(p => p.from_ms <= t[i]! && t[i]! < p.to_ms);
    if (now !== uncovered) (now ? starts : ends).push(i);
    uncovered = now;
  }
  // Maximize sum(S[end]-S[start]). The difference-constraint dual sends
  // one unit from each start to an end. Shortest paths give costs and an
  // integral min-cost matching is optimal. Reversing the signs gives min.
  function maximum(src: number[], dst: number[]): bigint {
    const memo: bigint[] = [];
    function match(index: number, mask: number): bigint {
      if (index === src.length) return 0n;
      if (memo[mask] !== undefined) return memo[mask];
      let best = infinity;
      for (let j=0; j<dst.length; j++) {
        if (mask & (1<<j)) continue;
        const cost = d[src[index]!]![dst[j]!]! + match(index+1, mask | (1<<j));
        if (cost < best) best = cost;
      }
      return memo[mask] = best;
    }
    return match(0, 0);
  }
  return [Number(-maximum(ends, starts)), Number(maximum(starts, ends))];
}

/** Only called after all pins have been read with a single, unchanged app token. */
export function decideAuthorizedClaims(
  pins: readonly FullClaimPin[], rows: readonly Measurement[], requiredMs: number,
): JointDecision {
  if (!pins.length || pins.length > MAX_CLAIMS || rows.length !== pins.length ||
      !Number.isSafeInteger(requiredMs) || requiredMs < 1) return 'unresolved';
  const proposed = rows.at(-1)!;
  const seen = new Map<string, Measurement>();
  let bounds: Bounds | undefined;
  for (let i=0; i<rows.length; i++) {
    const m = rows[i]!, p = pins[i]!;
    // Reuse the two-pin gate for identity, policy, digest, cutoff, exact
    // milliseconds, finality, coverage, expiry and pair consistency.
    const pair = overlapAuthorizedMeasurements(p, m, pins.at(-1)!, proposed);
    if (pair.state !== 'bounded' || p.allocatedMs !== m.total_milliseconds || m.superseded !== false)
      return 'unresolved';
    const id = m.id.toLowerCase();
    const earlier = seen.get(id);
    if (earlier && (earlier.from_ms !== m.from_ms || earlier.to_ms !== m.to_ms ||
        earlier.total_milliseconds !== m.total_milliseconds)) return 'unresolved';
    seen.set(id,m);
    if (i===0 && rows.length===2) bounds = [pair.additionalMinMs, pair.additionalMaxMs];
  }
  if (rows.length === 1) bounds = [proposed.total_milliseconds, proposed.total_milliseconds];
  bounds ??= jointBounds(rows);
  if (!bounds) return 'unresolved';
  return bounds[0] >= requiredMs ? 'established' : bounds[1] < requiredMs ? 'not_enough_new' : 'unresolved';
}
