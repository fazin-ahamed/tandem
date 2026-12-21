import {test} from 'node:test';
import assert from 'node:assert/strict';
import {present, runComparison} from './compare-measurements.mjs';
const p='10000000-0000-4000-8000-000000000001';
const l='10000000-0000-4000-8000-000000000002';
const r='10000000-0000-4000-8000-000000000003';
test('legacy figure comparisons do not turn unavailable evidence into zero',()=>{
 assert.match(present({state:'unavailable'}),/No change calculated/);
 assert.doesNotMatch(present({state:'unavailable'}),/0 ms/);
});
test('reads exact pins through the real SDK method, not a guessed current value', async()=>{
 let seen;
 const view=await runComparison({measurements:{compare:async(a,b)=>{seen=[a,b];return {state:'comparable',coverage:'limited',changeMilliseconds:-395,displayedChangeSeconds:0};}}},[p,l,'rev_1',r,'rev_2']);
 assert.deepEqual(seen,[{measurementId:l,projectId:p,revision:'rev_1'},{measurementId:r,projectId:p,revision:'rev_2'}]);
 assert.match(view,/-395 ms/);
 assert.match(view,/0 s/);
 assert.match(view,/Limited coverage/);
 assert.match(view,/not a fraud finding/);
});
test('do not present arbitrary formatting or partial details for invalid or unrecognized responses',()=>{
 assert.throws(()=>present({state:'comparable',coverage:'PRIVATE',changeMilliseconds:0,displayedChangeSeconds:0}));
 assert.throws(()=>present({state:'comparable',coverage:'supported',changeMilliseconds:'PRIVATE',displayedChangeSeconds:0}));
 assert.match(present({state:'scope_mismatch'}),/aren’t comparable/);
});
test('bad IDs cannot perform an API read',async()=>{
 let attempted=false;
 await assert.rejects(runComparison({measurements:{compare:async()=>{attempted=true;}}},['not-an-id',l,'rev_1',r,'rev_2']),TypeError);
 assert.equal(attempted,false);
});
