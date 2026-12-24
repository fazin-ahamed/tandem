// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { buildLedger, queryLedger, DAY_MS } from './ledger.mjs';

const r=(kind,project,run,start,end)=>run?{kind,project,run,start,end}:{kind,project,start,end};
const trace=(rows)=>rows.map(([k,p,u,a,b])=>r(k,p,u,a*1000,b*1000));
const show=(rows,end,policy)=>queryLedger(buildLedger(rows,policy),0,end);
let n=0;
function test(name,callback) { callback(); ++n; console.log('PASS',name); }
const examples=[
 ['nested',120,[['work','P','coordinator',10,20],['work','P','coordinator',75,85],
 ['wait','P','coordinator',20,75],['wait','P','coordinator',85,100],['work','P','a',20,70],
 ['work','P','b',30,85],['work','P','c',50,60]], [75,135,15,3,0,0]],
 ['two devices',120,[['work','A','a',0,90],['work','B','b',40,110],
 ['wait','A','a',90,120],['wait','B','b',110,115],['human','A',null,20,50],
 ['human','B',null,40,55]], [110,160,10,2,35,10]],
 ['same run duplicate subspan',60,[['work','A','a',5,50],['work','A','a',10,20],
 ['work','B','b',40,55],['wait','B','b',55,60]], [50,60,5,2,0,0]],
 ['quiet reading or AFK (identical passive stream)',120,[['work','A','a',10,30],
 ['wait','A','a',30,90],['presence','A',null,0,120]], [20,20,60,1,0,0]],
];
for (const [name,end,rows,expected] of examples) {
  test('outside reviewer: '+name,()=> {
    const q=show(trace(rows),end*1000);
    assert.deepEqual([q.observedExecWallMs/1000,q.observedRunMs/1000,q.waitOnlyMs/1000,
      q.peakActive,q.observedHumanWallMs/1000,q.humanProjectConflictMs/1000],expected);
    if(name==='two devices') {
      assert.deepEqual({...q.byProject},{A:20000,B:5000}); assert.equal(q.boundedHumanMs,25000);
    }
  });
}
test('eight parallel agents are not eight operator-hours or eight allowances',()=> {
  const rows=[], short=trace([['human','P',null,0,5]]);
  for(let i=0;i<8;i++) rows.push(...trace([['work','P','r'+i,0,905],['grant','P','r'+i,0,905]]));
  const prereg={num:1,den:4,capMs:60000};
  const single=show(short.concat(rows.slice(0,2)),905000,prereg);
  const all=show(short.concat(rows),905000,prereg);
  for (const [q,parallel] of [[single,1],[all,8]]) {
    assert.equal(q.boundedHumanMs,5000);assert.equal(q.observedRunMs,905000*parallel);
    assert.equal(q.observedExecWallMs,905000);assert.equal(q.delegatedCandidateMs,900000);
    assert.equal(q.delegatedAllowanceMs,60000);assert.equal(q.experimentalTotalMs,65000);
  }
  assert.equal(show(short.concat(rows),905000).experimentalTotalMs,5000);
});
test('no grant from another run or project; only time with positive work and grant survives',()=> {
  const rows=trace([['grant','P','parent',0,10],['work','P','child',0,10],['presence','P',null,0,5]]);
  assert.equal(show(rows,10000,{num:1,den:1,capMs:DAY_MS}).delegatedCandidateMs,0);
});
test('multiple qualifying projects: withhold; unsupported rival execution alone never transfers grant',()=> {
  const rows=trace([['grant','A','a',0,20],['grant','B','b',0,10],
   ['work','A','a',0,20],['work','B','b',0,20]]);
  const q=show(rows,20000,{num:1,den:1,capMs:DAY_MS});
  assert.equal(q.projectConflictMs,10000);assert.deepEqual({...q.byProject},{A:10000});
});
test('phase conflict, scoped outage, other run independent, conflicting project binding quarantined',()=> {
  const rows=[r('work','A','a',0,15),r('wait','A','a',5,10),r('gap','A','a',10,15),
    r('work','B','b',6,8),r('work','X','wrong',0,2),r('grant','Y','wrong',2,3)];
  const ledger=buildLedger(rows), q=queryLedger(ledger,0,15);
  assert.equal(q.observedExecWallMs,7);assert.equal(q.waitOnlyMs,0);assert.equal(q.modeConflictWallMs,5);
  assert.equal(q.explicitGapWallMs,5);assert.equal(q.conflictedBindingWallMs,3);
  assert.equal(ledger.conflictingRunKeys,1);
});
test('display cuts cannot replenish budget or discard fractions',()=> {
 const rows=[r('work','A','a',0,7),r('grant','A','a',0,7),r('work','B','b',10,40),
   r('grant','B','b',10,40)];
 const l=buildLedger(rows,{num:1,den:3,capMs:5});
 const a=queryLedger(l,0,7), b=queryLedger(l,7,40), total=queryLedger(l,0,40);
 assert.equal(a.delegatedAllowanceMs,2);assert.equal(b.delegatedAllowanceMs,3);
 assert.equal(total.delegatedAllowanceMs,5);assert.deepEqual({...total.byProject},{A:2,B:3});
 assert.equal(queryLedger(l,12,13).delegatedAllowanceMs,0);
 assert.equal(queryLedger(l,37,40).delegatedAllowanceMs,0);
});
test('validation: reject malformed row, unnamed project, overlarge policy, out-of-epoch range',()=> {
 assert.throws(()=>buildLedger([r('untrusted','P','a',0,9)]));
 assert.throws(()=>buildLedger([r('human','',null,0,9)])); assert.throws(()=>buildLedger([r('work','P','',0,4)]));
 assert.throws(()=>buildLedger([r('work','P','r',3,3)])); assert.throws(()=>buildLedger([],{num:2.1,den:3}));
 assert.throws(()=>buildLedger([],{num:2,den:1})); assert.throws(()=>buildLedger([],{capMs:DAY_MS+1}));
 assert.throws(()=>queryLedger(buildLedger([]),-1,3));
});
test('optional editor, terminal presence or its removal never changes policy or human time',()=> {
 const policy={num:1,den:5,capMs:50000};
 const solo=[r('work','A','a',0,10000),r('grant','A','a',0,10000),r('human','A',null,0,100)];
 const q=show(solo,10000,policy), withExtension=show(solo.concat([r('presence','A',null,0,8000),r('presence','B',null,300,900)]),10000,policy);
 assert.equal(q.boundedHumanMs,100);assert.equal(q.delegatedAllowanceMs,1980);
 for(const key of Object.keys(q)) if(!['weakPresenceNoBoundedHumanMs','delegatedCandidateWithWeakPresenceMs'].includes(key)) assert.deepEqual(q[key],withExtension[key]);
 assert.equal(q.weakPresenceNoBoundedHumanMs,0);assert.equal(withExtension.weakPresenceNoBoundedHumanMs,7900);
 assert.equal(withExtension.delegatedCandidateWithWeakPresenceMs,7900);
});
function zeros(){
 return {boundedHumanMs:0,delegatedCandidateMs:0,delegatedAllowanceMs:0,experimentalTotalMs:0,observedExecWallMs:0,
 observedRunMs:0,waitOnlyMs:0,peakActive:0,explicitGapWallMs:0,conflictedBindingWallMs:0,projectConflictMs:0,
 weakPresenceNoBoundedHumanMs:0,delegatedCandidateWithWeakPresenceMs:0,noBoundedHumanObservationMs:0,observedHumanWallMs:0,humanProjectConflictMs:0,modeConflictWallMs:0,byProject:{}};
}
// Deliberately slow and independent oracle: reconstruct sets from the raw rows at each integer time.
function oracle(rows,policy,start,end){
 const keys=[...new Set(rows.filter(z=>z.run).map(z=>z.run))];
 const bad=new Set(keys.filter(k=> new Set(rows.filter(z=>z.run===k).map(z=>z.project)).size>1));
 const counts=zeros(); let candidates=0;
 for(let t=0;t<end;t++) {
   const active=rows.filter(z=>z.start<=t&&t<z.end);
   const hs=[...new Set(active.filter(z=>z.kind==='human').map(z=>z.project))];
   let exec=0,wait=0,gap=0,clash=0; const owners=new Set();
   for (const k of keys) if (!bad.has(k)) {
    const run=active.filter(z=>z.run===k); const has=kind=>run.some(z=>z.kind===kind);
    if(has('gap')) {gap++;continue;}
    if(has('wait') && has('work')) {clash++;continue;}
    if(has('wait')) {wait++;continue;}
    if(has('work')) {exec++;if(has('grant')) owners.add(run[0].project);}
   }
   const present=active.some(z=>z.kind==='presence'),single=hs.length===1, eligible=!hs.length&&owners.size===1;
   const before=candidates;if(eligible)candidates++;
   if(t<start) continue;
   const allowance=eligible?Math.min(policy.capMs,Math.floor(candidates*policy.num/policy.den))
     -Math.min(policy.capMs,Math.floor(before*policy.num/policy.den)):0;
   if(single) counts.byProject[hs[0]]=(counts.byProject[hs[0]]||0)+1;
   if(allowance){const k=[...owners][0];counts.byProject[k]=(counts.byProject[k]||0)+allowance;}
   counts.observedExecWallMs+=Boolean(exec);counts.observedRunMs+=exec;counts.peakActive=Math.max(counts.peakActive,exec);
   counts.waitOnlyMs+=!exec&&!!wait; counts.modeConflictWallMs+=Boolean(clash); counts.explicitGapWallMs+=Boolean(gap);
   counts.conflictedBindingWallMs+=active.some(z=>bad.has(z.run));counts.observedHumanWallMs+=Boolean(hs.length);
   counts.humanProjectConflictMs+=hs.length>1;counts.noBoundedHumanObservationMs+=!hs.length;
   counts.boundedHumanMs+=single;counts.delegatedCandidateMs+=eligible;counts.delegatedAllowanceMs+=allowance;
   counts.weakPresenceNoBoundedHumanMs+=present&&!hs.length;counts.delegatedCandidateWithWeakPresenceMs+=present&&eligible;
   counts.projectConflictMs+=hs.length>1||(!hs.length&&owners.size>1);
   counts.experimentalTotalMs+=Number(single)+allowance;
 }
 return counts;
}
test('512 seeded differential histories; shuffled replay, split queries, duplication and independent millisecond oracle',()=> {
 let seed=0x17d10eaf; const next=n=>{seed=(Math.imul(seed,1664525)+1013904223)>>>0;return Math.floor(seed/4294967296*n)};
 for(let testno=0;testno<512;testno++){
  const kinds=['human','presence','work','wait','gap','grant'],rows=[];
  for(let i=0,limit=2+next(45);i<limit;i++){
   const k=kinds[next(6)], id=next(4), x=next(47), y=x+1+next(48-x);
   const h=['human','presence'].includes(k);
   rows.push(r(k,'p'+(h?next(3):((id+(next(55)===0?1:0))%3)),h?null:'r'+id,x,y));
  }
  const num=next(6),policy={num,den:num+1+next(5),capMs:next(29)};
  const ed=25+next(24),st=next(12),l=buildLedger(rows,policy),out=queryLedger(l,st,ed);
  assert.deepEqual({...out,byProject:{...out.byProject}},oracle(rows,policy,st,ed));
  const copies=rows.concat(rows).reverse();assert.deepEqual(queryLedger(buildLedger(copies,policy),st,ed),out);
  const mid=st+next(ed-st+1), first=queryLedger(l,st,mid), last=queryLedger(l,mid,ed);
  for(const k of Object.keys(out)) {
   if(k==='byProject') {for(const project of new Set([...Object.keys(first[k]),...Object.keys(last[k])]))
    assert.equal((first[k][project]||0)+(last[k][project]||0),out[k][project]||0);}
   else if(k==='peakActive') assert.equal(Math.max(first[k],last[k]),out[k]);
   else assert.equal(first[k]+last[k],out[k],k);
  }
  assert.ok(out.experimentalTotalMs<=ed-st);
  assert.equal(Object.values(out.byProject).reduce((a,b)=>a+b,0),out.experimentalTotalMs);
 }
});
console.log(n+' checks passed.');
