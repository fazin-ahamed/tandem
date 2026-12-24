// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const assert=require('node:assert/strict');
const {runPi}=require('./pi-fixture.cjs');
const {PiCapture}=require('./pi-preview.cjs');
async function main(){
 const missing=process.argv[3]==='--missing-file-control';
 if((process.argv.length!==3&&!(process.argv.length===4&&missing))||process.argv[2]!=='--run-loopback-fixture')throw Error('Explicit opt-in required: --run-loopback-fixture');
 const cap=new PiCapture();
 const native=await runPi((f,t)=>cap.observe(f,t),{binary:process.env.TANDEM_PI_BINARY||'pi',missingFile:missing});
 const summary=cap.summary();
 assert.equal(native.status.code,0);
 assert.equal(native.provider.requests,2);
 assert.equal(native.provider.matchingToolOutputs,1);
 assert.equal(native.provider.markerInOutput,!missing);
 assert.equal(native.provider.rejected,0);
 assert.equal(summary.coverage,'complete');
 assert.equal(summary.toolWindows.length,1);
 assert.equal(summary.toolWindows[0].outcome,missing?'failed':'completed');
 assert.equal(summary.elapsedWindows.length,1);
 assert.equal(summary.humanActionPoints.length,0);
 assert.equal(summary.missingBoundaries,0);
 assert.equal(summary.officialMinutesChanged,0);
 console.log(JSON.stringify({mode:missing?'missing-file-control':'successful-synthetic-read',native,summary},null,2));
}
main().catch(e=>{console.error('Native Pi fixture:',e.message);process.exitCode=1;});
