'use strict';
const assert=require('node:assert/strict'),{test}=require('node:test'),{execFileSync}=require('node:child_process');
const {normalizeTerminalPreview:n}=require('./harness.cjs');
const {Capture}=require('../terminal-pilot/terminal.cjs');
const hit=require('../terminal-pilot/native-pi-evidence.json'),miss=require('../terminal-pilot/native-pi-negative-evidence.json');
const scope={captureId:'capture-1',clockEpoch:'epoch-1',taskId:'task-1'};
test('native Pi cached fixture hit and miss differ in tool outcome, not human attribution',()=>{
 const success=n(hit,scope), failure=n(miss,scope);
 assert.equal(success.windows.find(w=>w.kind==='tool-in-flight').outcome,'completed');
 assert.equal(failure.windows.find(w=>w.kind==='tool-in-flight').outcome,'failed');
 assert.equal(miss.native.status.code,0);
 assert.equal(failure.capabilities.humanActionPoints,false);
 assert.equal(success.capabilities.humanInteractionSpans,false);
});
function codex(){
 const c=new Capture({enabled:true}),r={threadId:'private-thread',turnId:'private-turn'},item={id:'private-item',type:'commandExecution',command:'private-command'};
 c.observe({method:'turn/started',params:{...r,turn:{id:r.turnId}}},0);
 c.observe({method:'item/started',params:{...r,item}},10);
 c.observe({id:42,method:'item/commandExecution/requestApproval',params:{...r,itemId:item.id}},12);
 c.recordOwnerDecision(42,'accept',13);
 c.observe({method:'serverRequest/resolved',params:{threadId:r.threadId,requestId:42}},15);
 c.observe({method:'item/completed',params:{...r,item}},20);
 c.observe({method:'turn/completed',params:{...r,turn:{id:r.turnId}}},30);
 return c.summary();
}
test('Codex preserves machine lanes but a serialized local choice is not trusted human input',()=>{
 const before=codex();assert.equal(before.humanActionPoints.length,1);
 const z=n(before,scope);
 assert.deepEqual(z.windows.map(w=>[w.kind,w.startMs,w.endMs,w.outcome]),[['agent-envelope',0,30,undefined],['tool-in-flight',10,20,'unknown'],['approval-wait',12,15,undefined]]);
 assert.equal(z.capabilities.humanActionPoints,false);
 assert.doesNotMatch(JSON.stringify(z),/private-thread|private-turn|private-item|private-command|"accept"|"choice"/);
 const other=structuredClone(before);other.toolWindows[0].session='a9';
 assert.throws(()=>n(other,scope),RangeError);
});
test('retries stable and conflicting or malformed machine windows never silently count',()=>{
 const input=structuredClone(hit.summary),[tool]=input.toolWindows;
 input.toolWindows.push({...tool},{...tool,operation:'tool1'},{...tool,operation:'tool1',end:211},{...tool,operation:'tool2',epoch:'foreign'});
 input.humanActionPoints=[{prompt:'PRIVATE-PROMPT'}];
 const z=n(input,scope);
 assert.deepEqual(z.windows.map(x=>x.operation),['agent','tool0']);
 assert.equal(z.diagnostics.ambiguousWindows,1);
 assert.equal(z.diagnostics.malformedWindows,1);
 input.toolWindows.reverse();
 assert.deepEqual(z,n(input,scope));
 assert.doesNotMatch(JSON.stringify(z),/PRIVATE-PROMPT/);
});
test('scope is caller-supplied; raw, oversized, and disabled preview imports fail',()=>{
 assert.equal(n({...hit.summary,taskId:'spoofed'}, {...scope,taskId:null}).scope.taskId,null);
 assert.throws(()=>n({type:'tool_execution_end'},scope),TypeError);
 assert.throws(()=>n({...hit.summary,toolWindows:Array(8193)},scope),RangeError);
 assert.throws(()=>n(new Capture().summary(),scope),TypeError);
 assert.throws(()=>n(hit,{...scope,clockEpoch:'/private/path'}),TypeError);
});
test('CLI real captured negative-control fixture remains machine-only',()=>{
 const shown=execFileSync(process.execPath,[require.resolve('./preview.cjs'),'--terminal',require.resolve('../terminal-pilot/native-pi-negative-evidence.json')],{encoding:'utf8'});
 assert.match(shown,/Project not linked/);assert.match(shown,/1 failed tool/);
 assert.match(shown,/Human interaction time was not observed/);assert.match(shown,/Official hours are unchanged/);
});
