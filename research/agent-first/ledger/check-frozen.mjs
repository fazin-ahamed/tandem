// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from 'node:fs';
import assert from 'node:assert/strict';
import {buildLedger,queryLedger} from './ledger.mjs';
const map={execution_wall_ms:'observedExecWallMs', execution_run_ms:'observedRunMs', wait_only_ms:'waitOnlyMs', peak_runs:'peakActive', human_union_ms:'observedHumanWallMs', manual_project_overlap_ms:'humanProjectConflictMs'};
const cases=JSON.parse(readFileSync(process.argv[2] || new URL('../fixtures/normalized.json',import.meta.url),'utf8')).cases;
for (const c of cases) {
 const q=queryLedger(buildLedger(c.rows),...c.window_ms);
 for(const [expected,actual] of Object.entries(map)) assert.equal(q[actual],c.expected[expected],c.id+'/'+expected);
 console.log('PASS',c.id);
}
console.log(cases.length+' frozen cases × '+Object.keys(map).length+' outputs matched');
