// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const MAX_WINDOWS=8192, MAX_OFFSET_MS=604800000;
const record=x=>x!==null&&typeof x==='object'&&!Array.isArray(x);
const counter=x=>Number.isSafeInteger(x)&&x>=0;
const offset=x=>counter(x)&&x<=MAX_OFFSET_MS;
const scopeAlias=x=>typeof x==='string'&&x.length<=64&&/^[a-z]/.test(x)&&!/[^a-z0-9_-]/.test(x);
const piStates=new Set(['waiting-for-agent','collecting','complete']);
const outcomes=new Set(['completed','failed']);
function nativeAlias(x,prefix) {
 if(typeof x!=='string'||!x.startsWith(prefix)||x.length>prefix.length+4)return false;
 const n=Number(x.slice(prefix.length));
 return counter(n)&&n<4096&&x===prefix+n;
}
function sameWindow(a,b) {
 return a.kind===b.kind&&a.activation===b.activation&&a.startMs===b.startMs&&a.endMs===b.endMs&&a.outcome===b.outcome;
}
// Input is a sanitized terminal preview, never a source of human attribution.
// Caller binds the unique local capture scope. Offsets describe observation, not CPU or attention.
function normalizeTerminalPreview(input,scope) {
 const {captureId,clockEpoch,taskId=null}=scope??{};
 if(!scopeAlias(captureId)||!scopeAlias(clockEpoch)||(taskId!==null&&!scopeAlias(taskId)))throw new TypeError('An opaque local capture and clock scope is required');
 const p=record(input)&&Object.hasOwn(input,'summary')?input.summary:input;
 if(!record(p)||p.officialMinutesChanged!==0||!counter(p.missingBoundaries)||!counter(p.ambiguousReceipts)||typeof p.truncated!=='boolean')throw new TypeError('Unsupported terminal shadow preview');
 const pi=Object.hasOwn(p,'elapsedWindows'),codex=Object.hasOwn(p,'turnWindows');
 if(pi===codex||(pi&&(!piStates.has(p.coverage)||Object.hasOwn(p,'approvalWindows')))||(codex&&p.mode!=='private-shadow'))throw new TypeError('Unsupported terminal shadow preview');
 const source=pi?'pi-terminal':'codex-terminal',clock=pi?'capture':'owner-client',epoch=pi?'receipt':'session-clock';
 const skipped=pi?p.additionalInvocationsSkipped:p.skippedOtherThreads;
 if(skipped!==undefined&&!counter(skipped))throw new TypeError('Invalid preview counters');
 const lanes=[['agent-envelope',pi?p.elapsedWindows:p.turnWindows],['tool-in-flight',p.toolWindows]];
 if(codex)lanes.push(['approval-wait',p.approvalWindows]);
 let total=0;
 for(const [,rows] of lanes) {
   if(!Array.isArray(rows))throw new TypeError('Invalid terminal preview lane');
   total+=rows.length;
   if(total>MAX_WINDOWS)throw new RangeError('Terminal preview window limit exceeded');
 }
 const byOperation=new Map(), ambiguous=new Set();
 let session=null,malformedWindows=0;
 for(const [kind,rows] of lanes) for(const raw of rows) {
   if(!record(raw)||raw.source!==source||raw.clock!==clock||raw.epoch!==epoch||raw.installation!=='local'||raw.project!==null||!offset(raw.start)||!offset(raw.end)||raw.end<=raw.start) {
     malformedWindows++;continue;
   }
   const {activation,operation}=raw,envelope=kind==='agent-envelope';
   const validIdentity=pi ? raw.session==='invocation'&&activation==='agent'&&(envelope?operation==='agent':nativeAlias(operation,'tool'))
     : [raw.session,activation,operation].every(x=>nativeAlias(x,'a'))&&raw.session!==activation&&raw.session!==operation&&(envelope===(activation===operation));
   if(!validIdentity){malformedWindows++;continue;}
   if(session!==null&&session!==raw.session)throw new RangeError('Terminal preview contains more than one receipt scope');
   session=raw.session;
   const w={kind,activation,operation,startMs:raw.start,endMs:raw.end};
   if(kind==='tool-in-flight')w.outcome=pi&&outcomes.has(raw.outcome)?raw.outcome:'unknown';
   const prev=byOperation.get(operation);
   if(!prev)byOperation.set(operation,w);
   else if(!sameWindow(prev,w))ambiguous.add(operation);
 }
 const windows=[...byOperation.values()].filter(w=>!ambiguous.has(w.operation));
 windows.sort((a,b)=>a.startMs-b.startMs||a.endMs-b.endMs||(a.operation<b.operation?-1:a.operation>b.operation?1:0));
 return {source,scope:{captureId,clockEpoch,taskId},timingBasis:'observer-receipt-offset',
  capabilities:{agentEnvelopes:true,toolInFlight:true,toolOutcomes:pi,approvalWaits:codex,humanActionPoints:false,humanInteractionSpans:false},
  diagnostics:{captureState:pi?p.coverage:p.mode,missingBoundaries:p.missingBoundaries,ambiguousReceipts:p.ambiguousReceipts,malformedWindows,ambiguousWindows:ambiguous.size,skippedOtherRuns:skipped??0,truncated:p.truncated},
  windows};
}
module.exports={normalizeTerminalPreview};
