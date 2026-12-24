// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const {explain}=require('./explain.cjs');
const assert=require('node:assert/strict');
const preview={officialMinutesChanged:0,elapsedWindows:[{start:40,end:100}],toolWindows:[{start:43,end:60,raw:'private'}],humanActionPoints:[],missingBoundaries:1};
const x=explain(preview);
assert.match(x,/Tool in flight: 3 ms to 20 ms/);
assert.match(x,/Human work duration not observed/);
assert.match(x,/1 observed issues/);
assert.match(x,/Official minutes changed: 0/);
assert.doesNotMatch(x,/raw|secret/);
assert.throws(()=>explain({...preview,officialMinutesChanged:40}));
assert.throws(()=>explain({...preview,toolWindows:[{start:99,end:-2}]}));
console.log('PASS private readable timeline and explicit unknown');
