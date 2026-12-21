// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
// Local, synthetic rehearsal. No network, filesystem, API, token, analytics, or score writes.
// Numeric aliases and the numeric "actors" below are fixture references, NOT authentication.
const REASONS = ['claim_contradiction', 'capture_gap', 'exact_retry', 'optional_signal_declined'];
const OUTCOMES = ['cannot_determine', 'note_discrepancy', 'close_without_action'];
const sameKeys = (o,ks) => o!==null && typeof o==='object' && !Array.isArray(o) &&
  Object.keys(o).length===ks.length && ks.every(k=>Object.hasOwn(o,k));
const check = ok => {if(!ok) throw Error('invalid rehearsal input');};
const allow = ok => {if(!ok) throw Error('packet unavailable');};
const num = n => Number.isSafeInteger(n)&&n>=0;
const id = n => num(n)&&n>0;
const exact = (a,b) => ['member','project','measurement','revision','root'].every(k=>a[k]===b[k]);
const snapshotKeys = ['member','project','measurement','revision','root'];
const deepFreeze = o => {if(o && typeof o==='object') {Object.values(o).forEach(deepFreeze);Object.freeze(o);}return o;};
const clone = x=>JSON.parse(JSON.stringify(x));
function spanUnion(spans){
 const sorted=spans.map(x=>x.slice()).sort((a,b)=>a[0]-b[0]||a[1]-b[1]),out=[];
 for(const [a,b] of sorted){const last=out.at(-1);
   if(last&&a<=last[1])last[1]=Math.max(last[1],b);else out.push([a,b]);}
 return out;
}
function createPilot(input){
 check(sameKeys(input,['scope','windowMs','totalCreditedMs','coverage','notices']));
 const {scope,windowMs,totalCreditedMs}=input;
 check(sameKeys(scope,snapshotKeys)&&snapshotKeys.every(k=>id(scope[k])));
 const boundScope={...scope};
 check(id(windowMs)&&windowMs<=31*86400000&&(totalCreditedMs===null||(num(totalCreditedMs)&&totalCreditedMs<=windowMs)));
 check(Array.isArray(input.coverage)&&input.coverage.length>0&&input.coverage.length<=4&&
   input.coverage.every(s=>['partial','unsupported','interrupted','observed'].includes(s)));
 check(Array.isArray(input.notices)&&input.notices.length<=10000);
 const reasons=[],ranges=[];
 for(const n of input.notices){
   check(sameKeys(n,[...snapshotKeys,'start','end','cause'])&&snapshotKeys.every(k=>id(n[k]))&&REASONS.includes(n.cause));
   check(num(n.start)&&id(n.end)&&n.start<n.end);
   if(!exact(boundScope,n))continue;
   check(n.end<=windowMs); reasons.push(n.cause);
   if(n.cause==='claim_contradiction')ranges.push([n.start,n.end]);
 }
 const span=spanUnion(ranges), status=span.length?'private_review':
    reasons.length&&reasons.every(x=>x==='exact_retry')?'accounting_only':'insufficient_evidence';
 const packet=deepFreeze({version:1,caseId:boundScope.root,projectId:boundScope.project,
  measurementId:boundScope.measurement,revision:boundScope.revision,windowDurationMs:windowMs,
  officialCreditedMs:totalCreditedMs,affectedWallWindowsMs:span,affectedWallMs:span.reduce((n,[a,b])=>n+b-a,0),
  disputedOfficialCreditMs:null,unaffectedOfficialCreditMs:null,coverage:[...new Set(input.coverage)].sort(),
  reason:'claim_contradiction',intentAssessment:'not_assessed',
  nextStep:'Review only the listed windows or record insufficient evidence; no official action.'});
 let ticket,lease,last=-1,resolution;
 const clock = t=>{allow(num(t)&&t>=last);last=t;};
 const active=(recipient,t)=>{allow(lease&&lease.recipient===recipient&&t>=lease.from&&t<lease.expires);};
 return Object.freeze({
  disposition:()=>({status,officialTimeChangeMs:0}),
  preview(member,recipient,t,expires){
   allow(member===boundScope.member&&status==='private_review'&&id(recipient));clock(t);
   allow(num(expires)&&expires>t&&expires-t<=7*86400000);
   lease=null;
   ticket=deepFreeze({recipient,expires,packet,warning:'Revocation stops new reads; already copied data is not erased.'});return ticket;
  },
  decide(member,v,d,t){
   allow(member===boundScope.member&&ticket&&v===ticket&&['approve','decline'].includes(d));clock(t);
   allow(t<v.expires);ticket=null;lease=d==='approve'?{from:t,expires:v.expires,recipient:v.recipient}:null;
  },
  read(recipient,t){active(recipient,t);clock(t);return clone(packet);},
  revoke(member,t){allow(member===boundScope.member);clock(t);ticket=null;lease=null;},
  resolve(recipient,outcome,t){
   active(recipient,t);clock(t);allow(OUTCOMES.includes(outcome)&&!resolution);
   resolution=deepFreeze({caseId:packet.caseId,measurementId:packet.measurementId,revision:packet.revision,
     outcome,officialTimeChangeMs:0,accountAction:'none'});return clone(resolution);
  }
 });
}
function example(){
 const scope={member:1,project:3,measurement:12,revision:7,root:8};
 const n=(start,end,ext={})=>({...scope,start,end,cause:'claim_contradiction',...ext});
 return {scope,windowMs:90000,totalCreditedMs:2000,coverage:['partial'],
  notices:[n(1000,5000),n(1000,5000),n(3000,7000),n(10000,14000),n(20000,28000,{revision:8}),
   n(29000,31000,{project:44}),n(80000,88000,{cause:'capture_gap'})]};
}
async function demo(){
 const rl=require('node:readline').createInterface({input:process.stdin,crlfDelay:Infinity});const answers=rl[Symbol.asyncIterator]();
 async function read(){const a=await answers.next();return a.done?'':a.value.trim();}
 try{
  const s=createPilot(example()),v=s.preview(1,4,10,70);
  console.log('TANDEM | private reviewer rehearsal | fictional data only; no network or saved files.');
  console.log('OWNER PREVIEW: recipient = sample organizer 4; exact packet below; expires at rehearsal time 70.');
  console.log(JSON.stringify(v.packet,null,2));console.log(v.warning);
  console.log('Act as owner: approve or decline?');
  const choice=await read();
  if(!['approve','decline'].includes(choice)){console.log('No permission. Nothing shared.');return;}
  s.decide(1,v,choice,11);
  if(choice==='decline'){console.log('Declined. No reviewer packet.');return;}
  const p=s.read(4,12);console.log('REVIEWER COPY | approved claim window only');
  console.log('Claim #'+p.measurementId+', revision '+p.revision+'. Coverage: '+p.coverage.join(', ')+'.');
  console.log('Affected wall windows (ms relative to the claim): '+JSON.stringify(p.affectedWallWindowsMs)+'.');
  console.log('Disputed wall duration: '+p.affectedWallMs+' ms; affected official credit: unknown. Pinned total: '+p.officialCreditedMs+' ms.');
  console.log('Act as reviewer: cannot_determine | note_discrepancy | close_without_action');
  const out=await read();if(!OUTCOMES.includes(out)){console.log('No decision recorded.');return;}
  const r=s.resolve(4,out,13);console.log('Recorded rehearsal outcome: '+r.outcome+'. No official time, payment, or account status changed.');
 } finally {rl.close();}
}
module.exports={createPilot,example};
if(require.main===module){
 if(process.argv.length===3&&process.argv[2]==='--demo') demo().catch(()=>{console.error('Rehearsal could not finish.');process.exitCode=1;});
 else{console.error('Usage: node reviewer-dry-run.cjs --demo (fictional data only)');process.exitCode=2;}
}
