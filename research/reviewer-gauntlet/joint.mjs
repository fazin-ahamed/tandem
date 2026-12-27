// SPDX-License-Identifier: AGPL-3.0-only
// Run through joint.py. This exercises the actual SDK solver, without network latency.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {jointBounds} from '../../sdk/typescript/dist/src/joint.js';

for (const [name, worlds] of Object.entries(JSON.parse(readFileSync(0,'utf8')))) {
  const results = {joint: [0,0,0], pair: [0,0,0]};
  const micros = [];
  for (const [input, required, truth] of worlds) {
    const rows = input.map(([from_ms,to_ms,total_milliseconds]) => ({from_ms,to_ms,total_milliseconds}));
    const last = rows.at(-1), total = last.total_milliseconds;
    const begin = performance.now();
    const joint = jointBounds(rows);
    micros.push((performance.now()-begin)*1000);
    // A conservative relaxation from each individual overlap bound.
    const pairs = rows.slice(0,-1).map(p => jointBounds([p,last]));
    const pair = [Math.max(0,total-pairs.reduce((s,[lo])=>s+total-lo,0)),Math.min(...pairs.map(p=>p[1]))];
    assert.ok(pair[0]<=joint[0] && joint[0]<=truth && truth<=joint[1] && joint[1]<=pair[1]);
    for (const [method,[lo,hi]] of Object.entries({joint,pair})) {
      const outcome = lo>=required ? 0 : hi<required ? 1 : 2;
      if (outcome !== 2) assert.equal(outcome===0,truth>=required);
      results[method][outcome]++;
    }
  }
  micros.sort((a,b)=>a-b);
  console.log(name,worlds.length,'[established, shortfall, unresolved]',results,
    'median/p95 us',...[0.5,0.95].map(q=>micros[Math.ceil(q*micros.length)-1].toFixed(2)));
}
