import {test} from 'node:test';
import assert from 'node:assert/strict';
import {compareCurrentViews} from './revision-compare.mjs';
const base={subject:'builder-fixture',project:'test-a',from:'2026-01-01',to:'2026-01-02',policy:'official-v1',metricDefinition:'definition-1',revision:'rev_1',status:'supported',totalSeconds:100};
test('compares known pinned totals for the same scope and policy, without allocating official time',()=>{
 assert.deepEqual(compareCurrentViews(base,{...base,revision:'rev_2',totalSeconds:105}),{status:'comparable',changeSeconds:5,coverage:'supported',leftRevision:'rev_1',rightRevision:'rev_2'});
});
test('unavailable readings and null totals never become zero or a deletion',()=>{
 for(const left of [null,{...base,totalSeconds:null},{...base,status:'unavailable'}]) {
  const result=compareCurrentViews(left,{...base,revision:'rev_2',totalSeconds:105});
  assert.deepEqual(result,{status:'unavailable',changeSeconds:null});
 }
});
test('different policy, project and window cannot be compared',()=>{
 for(const other of [{subject:'other'},{project:'other'},{from:'2025-01-01'},{policy:'other'},{metricDefinition:'definition-2'}]){
  assert.deepEqual(compareCurrentViews(base,{...base,...other,revision:'rev_2'}),{status:'scope-mismatch',changeSeconds:null});
 }
});
test('same revision cannot legitimately report two different totals',()=>{
 assert.deepEqual(compareCurrentViews(base,{...base,totalSeconds:99}),{status:'inconsistent',changeSeconds:null});
});

test('limited evidence is comparable only with the same disclosed status, never as a change in availability',()=>{
 const left={...base,status:'limited'};
 assert.equal(compareCurrentViews(left,{...left,revision:'rev_2'}).coverage,'limited');
 assert.deepEqual(compareCurrentViews(left,{...base,revision:'rev_2'}),{status:'inconsistent',changeSeconds:null});
});
