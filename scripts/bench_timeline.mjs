// SPDX-License-Identifier: AGPL-3.0-only
// In-process frame, totals and mobile-slot projection, not a browser benchmark.
// Node 24: git show <base>:apps/dashboard/src/lib/timeline.ts >/tmp/tandem-base.mts
//          node scripts/bench_timeline.mjs /tmp/tandem-base.mts
import { performance } from 'node:perf_hooks';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import * as candidate from '../apps/dashboard/src/lib/timeline.ts';

if (!process.argv[2]) throw new Error('Usage: node scripts/bench_timeline.mjs BASE_TIMELINE.mts');
const baseline = await import(pathToFileURL(resolve(process.argv[2])).href);
const day = 86_400_000;
const kinds = ['you', 'agent_alone', 'with_agent'];
let seed = 0x439512ef;
const rng = (max) => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) % max);
const quantile = (values, p) => [...values].sort((a, b) => a - b)[Math.ceil(values.length * p) - 1];
const summary = (values) => ({ p10: quantile(values, .1), p50: quantile(values, .5), p90: quantile(values, .9) });

function project(implementation, input) {
  const bounds = implementation.frame(input, 0, day);
  return [bounds, implementation.totals(input), implementation.slots(input, bounds)];
}

let checksum = 0;
const cells = [];
for (const segments of [0, 12, 1536, 20000]) {
  const input = Array.from({ length: segments }, (_, i) => {
    const start_ms = rng(day - 360_000);
    const span = 1000 + rng(300_000);
    return { start_ms, end_ms: start_ms + span, counted_ms: 1 + rng(span), kind: kinds[rng(3)], project_id: String(i % 12) };
  });
  if (!isDeepStrictEqual(project(baseline, input), project(candidate, input))) {
    throw new Error(`Projection differs for ${segments} segments`);
  }
  const perSample = segments < 20 ? 2000 : segments < 2000 ? 100 : 12;
  const measure = (implementation) => {
    const began = performance.now();
    for (let i = 0; i < perSample; i++) {
      const bounds = implementation.frame(input, 0, day);
      const totals = implementation.totals(input);
      const slots = implementation.slots(input, bounds);
      checksum += bounds[0] + totals.counted + slots.length;
    }
    return 1000 * (performance.now() - began) / perSample;
  };
  for (let i = 0; i < 7; i++) { measure(baseline); measure(candidate); }
  const pairs = [];
  for (let i = 0; i < 21; i++) {
    if (i % 2) {
      const b = measure(candidate);
      pairs.push([measure(baseline), b]);
    } else {
      pairs.push([measure(baseline), measure(candidate)]);
    }
  }
  cells.push({ segments, perSample, pairs, baselineMicroseconds: summary(pairs.map(([a]) => a)),
    candidateMicroseconds: summary(pairs.map(([, b]) => b)), speedup: summary(pairs.map(([a, b]) => a / b)) });
}
console.log(JSON.stringify({ scope: 'synthetic V8 projection only, no DOM or HTTP', node: process.version, checksum, cells }, null, 2));
