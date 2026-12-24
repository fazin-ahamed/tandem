'use strict';
const {projectIntervals} = require('./intervals.cjs');
const alias = x => typeof x === 'string' && /^[a-z][a-z0-9_-]{0,63}$/.test(x);
const ms = x => Number.isSafeInteger(x) && x >= 0;
const validBounds = ({startMs,endMs}) => ms(startMs) && ms(endMs) && startMs < endMs;
const key = v => JSON.stringify(v);
const sort = (a,b) => a < b ? -1 : a > b ? 1 : 0;
const actions = new Set(['frame','choose-check','request-check','narrow','reject','revise','compare','retain-counterexample']);
const effects = new Set(['state-criterion','test-hypothesis','change-approach','narrow-scope','record-result','preserve-counterexample']);
const targets = new Set(['proposal','check','hypothesis','criterion','revision']);
const validScope = v => v != null && alias(v.captureId) && alias(v.clockEpoch) && (v.taskId===null || alias(v.taskId));
const scopeOf = ({captureId,clockEpoch,taskId}) => ({captureId,clockEpoch,taskId});
const sameScope = (a,b) => validScope(a) && key(scopeOf(a)) === key(b);
function rowOf(v) {
 const {type,id,actor,project,question,revision} = v;
 const p = {type,id,actor,project,question,revision};
 if(!alias(id)||!alias(actor)) return null;
 if(type==='gap') {
   if(!((project===null || alias(project)) && validBounds(v))) return null;
   return {type,id,actor,project,startMs:v.startMs,endMs:v.endMs};
 }
 if(![project,question,revision].every(alias)) return null;
 if(type==='interaction') return validBounds(v) ? {...p,startMs:v.startMs,endMs:v.endMs} : null;
 const {action,effect,target,targetKind,atMs} = v;
 if(type!=='decision'||!actions.has(action)||!effects.has(effect)||!alias(target)||!targets.has(targetKind)||!ms(atMs)) return null;
 return {...p,action,effect,target,targetKind,atMs};
}
function buildEvidence({scope,subject,terminal=null,ownerUiReceipts=[]}) {
 if(!validScope(scope)||!alias(subject)||!Array.isArray(ownerUiReceipts)) throw new TypeError('Invalid evidence request');
 if(ownerUiReceipts.length>8192) throw new RangeError('Owner receipt limit exceeded');
 scope=scopeOf(scope);
 const diagnostics={conflictingOwnerReceipts:0,excludedOwnerReceipts:0,malformedOwnerReceipts:0,clockMismatch:false,machineIncomplete:false,coverageGapReceipts:0};
 // Only the capture owner may supply these local receipts. Importers must never
 // copy any fields from terminal JSON into this parameter; it is not a verifier.
 const candidates=new Map(), conflicts=new Set();
 for(const raw of ownerUiReceipts) {
   if(!raw || raw.actor!==subject || scope.taskId===null || !sameScope(raw.scope,scope)) { diagnostics.excludedOwnerReceipts++; continue; }
   const row=rowOf(raw);
   // If an authoritative source uses an existing ID with malformed semantics,
   // retaining only the well-formed version can hide the conflict.
   if(!row) { diagnostics.malformedOwnerReceipts++; if(alias(raw.id)) conflicts.add(raw.id); continue; }
   const existing=candidates.get(row.id);
   if(existing && key(existing)!==key(row)) conflicts.add(row.id);
   if(!existing) candidates.set(row.id,row);
 }
 diagnostics.conflictingOwnerReceipts=[...conflicts].filter(id=>candidates.has(id)).length;
 const rows=[...candidates.values()].filter(x=>!conflicts.has(x.id));
 diagnostics.coverageGapReceipts=rows.filter(x=>x.type==='gap').length;
 const decisions=rows.filter(x=>x.type==='decision').sort((a,b)=>a.atMs-b.atMs||sort(a.id,b.id)).map(
  ({id,actor,project,question,revision,action,effect,target,targetKind,atMs})=>({id,actor,project,question,revision,action,effect,target,targetKind,atMs,attribution:'supplied-owned-ui-fixture',durationBasis:'point-only',outcome:'not-observed'})
 );
 const timing=projectIntervals(rows.filter(x=>x.type!=='decision').map(({type,project,startMs,endMs})=>({kind:type,project,startMs,endMs})));
 let machine={source:null,agentEnvelopeMs:null,toolInFlightMs:null,approvalWaitMs:null,failedTools:null,processExit:null};
 if(terminal!==null && !sameScope(terminal.scope,scope)) diagnostics.clockMismatch=true;
 if(terminal!==null && !diagnostics.clockMismatch) {
   const spans=Array.isArray(terminal.windows)?terminal.windows.filter(v=>v && validBounds(v)):[];
   const lane=kind=>projectIntervals(spans.filter(x=>x.kind===kind).map(({startMs,endMs})=>({kind:'agent',startMs,endMs,project:'local'}))).agentWallMs;
   const tools=spans.filter(x=>x.kind==='tool-in-flight');
   const d=terminal.diagnostics ?? {};
   diagnostics.machineIncomplete=!Array.isArray(terminal.windows)||spans.length!==terminal.windows.length || Boolean(['waiting-for-agent','collecting'].includes(d.captureState) || d.missingBoundaries || d.malformedWindows || d.ambiguousWindows || d.ambiguousReceipts || d.truncated);
   machine={source:['pi','codex','pi-terminal','codex-terminal'].includes(terminal.source)?terminal.source:null,agentEnvelopeMs:lane('agent-envelope'),toolInFlightMs:lane('tool-in-flight'),approvalWaitMs:lane('approval-wait'),failedTools:tools.some(x=>x.outcome==='failed'||(x.outcome==='completed'||x.outcome==='succeeded'))?tools.filter(x=>x.outcome==='failed').length:null,processExit:Number.isInteger(d.nativeProcessExit)&&d.nativeProcessExit>=0&&d.nativeProcessExit<=255?d.nativeProcessExit:null};
 }
 return {schemaVersion:1,scope,subject,decisions,humanInteractionMs:timing.interactionMs||null,explicitGapMs:timing.unknownMs,sharedInteractionMs:timing.sharedMs,exclusiveInteractionMsByProject:Object.fromEntries(Object.entries(timing.byProject).filter(([,duration])=>duration>0)),productiveStruggleDurationMs:null,machine,diagnostics,officialMinutesChanged:0};
}
function elapsed(value) {
 if(value<1000)return value+' ms';
 if(value%60000===0)return value/60000+' min';
 return String(value/1000)+' s';
}
function explainEvidence(report) {
 const m=report.machine,d=report.diagnostics;
 const lines=[report.scope.taskId===null?'Project not linked to this capture.':`Task: ${report.scope.taskId}`];
 for(const p of report.decisions) lines.push(`${p.actor} on ${p.project}: ${p.action} on ${p.revision}; ${p.targetKind} ${p.target}; stated purpose: ${p.effect} (question ${p.question}). Supplied fixture attribution; decision only; outcome not observed.`);
 if(!report.decisions.length) lines.push('No attributable decisions in this evidence. This does not say whether the builder worked.');
 if(report.humanInteractionMs===null) lines.push(d.coverageGapReceipts ? 'No qualifying human interaction time could be measured from the supplied windows. This is not time worked.' : 'Human interaction time was not observed.');
 else lines.push(`${report.humanInteractionMs} ms of observed human interaction. This is not a measure of thinking or productive-struggle duration.`);
 if(report.sharedInteractionMs>0) lines.push(`${report.sharedInteractionMs} ms has overlapping project evidence and was not assigned to an individual project.`);
 if(report.explicitGapMs>0) lines.push(`${report.explicitGapMs} ms had explicitly missing or paused coverage, not confirmed idle time.`);
 if(d.coverageGapReceipts>0 && !(report.explicitGapMs>0)) lines.push('Coverage was paused or missing for at least one scope; other observed interaction does not fill that scope.');
 if(d.clockMismatch) lines.push('The terminal capture did not match this clock and task and was excluded.');
 if(d.machineIncomplete) lines.push('Some terminal boundaries are missing or ambiguous; any displayed machine time covers complete observed windows only.');
 if(m.source) lines.push(`Machine source: ${m.source}; times are local receipt offsets.`);
 if(m.agentEnvelopeMs!==null) lines.push(`Agent lifecycle was observed for ${elapsed(m.agentEnvelopeMs)} elapsed on the capture clock; not human time.`);
 if(m.toolInFlightMs!==null) lines.push(`Tool requests were in flight for ${elapsed(m.toolInFlightMs)}; not CPU or human time.`);
 if(m.approvalWaitMs!==null) lines.push(`Approval waits covered ${m.approvalWaitMs} ms; not human work time.`);
 if(m.failedTools>0) lines.push(`${m.failedTools} failed tool${m.failedTools===1?'':'s'} observed.`);
 if(m.processExit!==null) lines.push(`Process exit code ${m.processExit}; distinct from individual tool outcomes.`);
 if(d.conflictingOwnerReceipts) lines.push('Conflicting owner receipts excluded, not interpreted as a lack of work.');
 lines.push('Productive-struggle duration is not measured. Official hours are unchanged.');
 return lines.join('\n');
}
module.exports={buildEvidence,explainEvidence};
