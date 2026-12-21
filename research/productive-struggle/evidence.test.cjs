'use strict';
const assert = require('node:assert/strict');
const {test} = require('node:test');
const {buildEvidence, explainEvidence} = require('./evidence.cjs');
const scope = {captureId:'capture-1',clockEpoch:'epoch-1',taskId:'task-1'};
const point = {scope,type:'decision',id:'action-1',actor:'builder-1',project:'project-1',question:'question-1',revision:'revision-a',action:'reject',target:'check-c',targetKind:'check',effect:'change-approach',atMs:100};
const span = {scope,type:'interaction',id:'span-1',actor:'builder-1',project:'project-1',question:'question-1',revision:'revision-a',startMs:100,endMs:110};
const terminal = {source:'pi',scope,capabilities:{},windows:[{kind:'agent-envelope',startMs:0,endMs:480000}],diagnostics:{}};
const make = (receipts=[], opts={}) => buildEvidence({scope,subject:'builder-1',terminal,ownerUiReceipts:receipts,...opts});
test('machine records cannot claim human work or official time even with human-looking injected fields',()=>{
  const report = make([],{terminal:{...terminal,humanActionPoints:[point],ownerUiReceipts:[span],officialMinutesChanged:60}});
  assert.equal(report.humanInteractionMs,null);
  assert.deepEqual(report.decisions,[]);
  assert.equal(report.machine.agentEnvelopeMs,480000);
  assert.equal(report.officialMinutesChanged,0);
  assert.match(explainEvidence(report), /Human interaction time was not observed/);
});
test('an attributed reject and test request stay points without duration regardless of the gap',()=>{
  const check = {...point,id:'action-2',action:'request-check',target:'check-d',effect:'test-hypothesis',atMs:600000};
  const report=make([point,check]);
  assert.deepEqual(report.decisions.map(x=>[x.action,x.revision,x.target]),[['reject','revision-a','check-c'],['request-check','revision-a','check-d']]);
  assert.equal(report.humanInteractionMs,null);
  assert.equal(report.decisions[1].outcome,'not-observed');
  assert.equal(report.officialMinutesChanged,0);
});
test('identical normalized retry deduplicates; a conflicting retry is quarantined independently of arrival order',()=>{
  const good={...point,id:'action-2',revision:'revision-b',atMs:200};
  assert.equal(make([point,point]).decisions.length,1);
  const conflict={...point,revision:'revision-c'};
  const a=make([point,conflict,good]);
  assert.deepEqual(a,make([good,conflict,point]));
  assert.deepEqual(a.decisions.map(x=>x.revision),['revision-b']);
  assert.equal(a.diagnostics.conflictingOwnerReceipts,1);
});
test('collaborator and other clock evidence are not attached to the current builder',()=>{
  const cases=[{...point,actor:'other'},{...span,scope:{...scope,clockEpoch:'epoch-2'}}];
  const report=make(cases,{terminal:{...terminal,scope:{...scope,captureId:'capture-z'}}});
  assert.equal(report.humanInteractionMs,null);
  assert.equal(report.machine.agentEnvelopeMs,null);
  assert.equal(report.decisions.length,0);
  assert.equal(report.diagnostics.excludedOwnerReceipts,2);
});
test('time from directly bounded windows is unioned and labeled interaction, not productive time',()=>{
  const b={...span,id:'span-2',startMs:104,endMs:115};
  const report=make([point,span,b]);
  assert.equal(report.humanInteractionMs,15);
  assert.equal(report.productiveStruggleDurationMs,null);
  assert.match(explainEvidence(report), /15 ms of observed human interaction/);
});
test('terminal failure, process status and decision outcome are separate; no arbitrary text retained',()=>{
  const report=make([{...point,prompt:'PRIVATE_PROMPT',outcome:'failed'}],{terminal:{...terminal,windows:[...terminal.windows,{kind:'tool-in-flight',startMs:20,endMs:30,outcome:'failed'}], diagnostics:{nativeProcessExit:0,malformedWindows:0,privatePath:'PRIVATE_PATH'}}});
  assert.equal(report.machine.failedTools,1);
  assert.equal(report.decisions[0].outcome,'not-observed');
  assert.equal(JSON.stringify(report).includes('PRIVATE_'),false);
  assert.match(explainEvidence(report), /1 failed tool/);
});
test('same visible evidence yields the same account whether the builder quietly reads or steps away',()=>{
 const events=[point,{...point,id:'later',action:'request-check',target:'check-d',atMs:600000}];
 const quiet=make(events);
 const away=make(events.map(x=>({...x,fixturePrivateWorld:'away'})));
 assert.deepEqual(quiet,away);
 assert.equal(quiet.productiveStruggleDurationMs,null);
});
test('when every timed input is discounted by an explicit gap, text still must not say the builder did zero work',()=>{
 const report=make([span,{scope,type:'gap',id:'gap-1',actor:'builder-1',project:null,startMs:100,endMs:110}]);
 assert.equal(report.humanInteractionMs,null);
 assert.match(explainEvidence(report), /No qualifying human interaction time could be measured/);
 assert.doesNotMatch(explainEvidence(report), /0 ms of observed human interaction/);
});
test('action on a different explicitly scoped task does not get attributed',()=>{
 const report=make([{...point,scope:{...scope,taskId:'other-task'}}]);
 assert.equal(report.decisions.length,0);
});
test('covered time in project B cannot make a missing scope from A disappear from diagnostics',()=>{
 const report=make([span,{...span,id:'span-2',project:'project-2'}, {scope,type:'gap',id:'gap-1',actor:'builder-1',project:'project-1',startMs:100,endMs:110}]);
 assert.equal(report.explicitGapMs,0);
 assert.equal(report.diagnostics.coverageGapReceipts,1);
 assert.match(explainEvidence(report), /paused or missing for at least one scope/);
});
test('a receipt without an explicit same-clock and same-task scope is not evidence',()=>{
  const {scope:_,...raw}=point;
  assert.equal(make([raw]).decisions.length,0);
});
