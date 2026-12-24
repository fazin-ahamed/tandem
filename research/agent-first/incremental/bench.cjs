// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic completed-run projection only. Counts visits, not performance.
'use strict';
const result=(function(seeds,n,steps){
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b), cmp=(a,b)=>a<b?-1:a>b?1:0;
function via(rs){let cnt=0,q=[],starts=[];for(const r of [...rs].sort((a,b)=>a.t-b.t||a.id-b.id||cmp(a.k,b.k))){cnt++;if(r.k=='open'){starts.push(r.t)}else if(starts.length===1){if(starts[0]<r.t)q.push([starts[0],r.t]);starts=[]}else{starts=[]}} return [q,cnt]}
const key=r=>r.dev+'/'+r.src+'/'+r.run+'/'+r.p, id=r=>r.dev+'/'+r.id, varid=r=>JSON.stringify([r.dev,r.id,r.src,r.run,r.p,r.t,r.k]);
let total={comparisons:0,full_identity_variants:0,dirty_identity_variants:0,full_run_rows:0,dirty_run_rows:0,full_runs:0,dirty_runs:0,tick_crossed:0,dup:0,removed:0,ambiguous:0};
for(let seed=1;seed<=seeds;seed++){let s=seed>>>0;const rnd=n=>((s=(Math.imul(1664525,s)+1013904223)>>>0)>>>8)%n;const raw=new Map(),old=new Map(),members=new Map(),snap=new Map(),pending=new Map();let cut=10;
const arr=new Array(n).fill(0).map((_,i)=>({id:i,dev:rnd(3),src:'src'+rnd(2),run:rnd(14),p:'p'+rnd(3),t:rnd(30),k:rnd(2)?'open':'close'}));
const sorting=(x)=>[...x.entries()].filter(([k,v])=>v.length).sort(([a],[b])=>cmp(a,b)).map(([k,v])=>[k,v]);
for(let step=0;step<steps;step++){let dirty=new Set(), kr=new Set(),batch=[1,3,8,16][rnd(4)],ncut=cut+(step%3==0?3:0);
for(let t=cut+1;t<=ncut;t++){for(const v of (pending.get(t)||[])){dirty.add(v);total.tick_crossed++}pending.delete(t)}cut=ncut;
for(let b=0;b<batch;b++){let r={...arr[rnd(n)]};let type=rnd(10);if(type<3){r.src='src'+rnd(2);r.p='p'+rnd(3);r.run=rnd(14);r.t=rnd(cut+12);r.k=rnd(2)?'open':'close'}
let i=id(r),v=varid(r);let g=raw.get(i)||new Map();if(type==4||type==5){let z=[...g.keys()];if(z.length){g.delete(z[rnd(z.length)]);total.removed++;dirty.add(i)}}else{if(g.has(v)){total.dup++}else{g.set(v,r);dirty.add(i);if(r.t>cut){let f=pending.get(r.t)||new Set;f.add(i);pending.set(r.t,f)}}}raw.set(i,g)}
for(let i of dirty){let vs=[...(raw.get(i)||new Map()).values()];total.dirty_identity_variants+=vs.length;vs=vs.filter(r=>r.t<=cut);if(vs.length>1)total.ambiguous++;let oldr=old.get(i),newr=vs.length===1?vs[0]:null;if(oldr&&newr&&varid(oldr)===varid(newr))continue;if(oldr){let k=key(oldr);members.get(k).delete(i);kr.add(k);old.delete(i)}if(newr){let k=key(newr);if(!members.has(k))members.set(k,new Map);members.get(k).set(i,newr);kr.add(k);old.set(i,newr)}}
for(let k of kr){let [out,c]=via((members.get(k)||new Map()).values());total.dirty_run_rows+=c;total.dirty_runs++;snap.set(k,out)}
const runs=new Map(),full=new Map();for(const [i,g] of raw){let vs=[...g.values()];total.full_identity_variants+=vs.length;vs=vs.filter(r=>r.t<=cut);if(vs.length!==1)continue;let r=vs[0],k=key(r);if(!runs.has(k))runs.set(k,[]);runs.get(k).push(r)}for(const [k,rs] of runs){let [out,c]=via(rs);full.set(k,out);total.full_run_rows+=c;total.full_runs++}
if(!same(sorting(full),sorting(snap)))throw Error(JSON.stringify([seed,step]));total.comparisons++;
}}
return total})(32,256,100);
process.stdout.write(JSON.stringify(result,null,2)+'\n');
