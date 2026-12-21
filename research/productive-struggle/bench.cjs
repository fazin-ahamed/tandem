'use strict';
const assert=require('node:assert/strict');
const {performance}=require('node:perf_hooks');
const os=require('node:os');
const {projectIntervals}=require('./intervals.cjs');
const {project:lifecycle}=require('../agent-first/lifecycle.cjs');
const span=(kind,project,startMs,endMs)=>({kind,project,startMs,endMs});
// Independent exact oracle: rescan input for each boundary-defined cell.
function reference(spans){
 const H=spans.filter(x=>x.kind==='interaction'),G=spans.filter(x=>x.kind==='gap'),A=spans.filter(x=>x.kind==='agent');
 const bounds=[...new Set(spans.flatMap(x=>[x.startMs,x.endMs]))].sort((a,b)=>a-b);
 const byProject=Object.fromEntries(H.map(x=>[x.project,0]));
 let h=0,g=0,a=0,b=0;
 for(let i=0;i+1<bounds.length;i++){
  const t=bounds[i], width=bounds[i+1]-t, live=x=>x.startMs<=t&&t<x.endMs;
  const activeGap=new Set(G.filter(live).map(x=>x.project));
  const eligible=new Set(activeGap.has(null)?[]:H.filter(x=>live(x)&&!activeGap.has(x.project)).map(x=>x.project));
  if(eligible.size){h+=width;if(eligible.size>1)b+=width;else byProject[eligible.values().next().value]+=width;}
  else if(activeGap.size)g+=width;
  if(A.some(live))a+=width;
 }
 return {interactionMs:H.length?h:null,unknownMs:G.length?g:null,agentWallMs:A.length?a:null,sharedMs:H.length?b:null,byProject};
}
function workloads(seed){
 let state=seed>>>0;const n=max=>{state=(Math.imul(state,1664525)+1013904223)>>>0;return Math.floor(state/4294967296*max);};
 const z={normal:[],fanout:[],reconnect:[],burst:[],sparse:[]};
 for(let i=0;i<80;i++){
  const t=i*16000+n(500),p='p'+i%7;
  z.normal.push(span('interaction',p,t,t+500+n(2000)),span('agent',p,t+2400,t+6000+n(8000)),span('interaction',p,t+13000,t+14500));
  if(i%4===0)z.normal.push(span('gap',null,t+9500,t+10500));
 }
 for(let i=0;i<24;i++){
  const t=i*14000,p='p'+i%7,q='p'+(i+1)%7;
  for(let j=0;j<24;j++){const a=t+n(2500);z.fanout.push(span('agent','p'+(i+j)%7,a,a+1000+n(11000)));}
  z.fanout.push(span('interaction',p,t+500,t+5000),span('interaction',q,t+1800,t+2700),span('gap',p,t+2000,t+2300));
 }
 for(let i=0;i<60;i++){
  const t=i*10000+n(100),p='p'+i%7;
  z.reconnect.push(span('interaction',p,t,t+1000),span('agent',p,t+400,t+6800),span('gap',null,t+4800,t+5100),span('interaction',p,t+6700,t+7200));
 }
 z.reconnect.push(...z.reconnect.slice(0,180).reverse());
 for(let i=0;i<760;i++){const t=5000+n(400);z.burst.push(span(['interaction','gap','agent'][i%3],'p'+i%7,t,t+1+n(140)));}
 for(let i=0;i<132;i++){
  const t=i*3600000+n(500),p='p'+i%7;
  z.sparse.push(span('interaction',p,t,t+200+n(2000)));
  if(i%3===0)z.sparse.push(span('agent',p,t+1200,t+3000));
  if(i%5===0)z.sparse.push(span('gap',null,t+4000,t+4800));
 }
 for(const rows of Object.values(z)){rows.forEach(Object.freeze);Object.freeze(rows);}
 return z;
}
const quant=(xs,f)=>{const a=[...xs].sort((x,y)=>x-y);return a[Math.ceil(f*a.length)-1];};
function compare(old,now,input){
 assert.deepEqual(old(input),now(input));
 function sample(fn){const t=performance.now();for(let i=0;i<3;i++)fn(input);return (performance.now()-t)/3;}
 for(let j=0;j<4;j++){sample(j%2?now:old);sample(j%2?old:now);}
 const pairs=Array.from({length:40},(_,i)=>{const oldFirst=i%2===0,x=sample(oldFirst?old:now),y=sample(oldFirst?now:old);return {old:oldFirst?x:y,new:oldFirst?y:x};});
 return {oldP50Ms:quant(pairs.map(x=>x.old),.5),newP50Ms:quant(pairs.map(x=>x.new),.5),
 oldP95Ms:quant(pairs.map(x=>x.old),.95),newP95Ms:quant(pairs.map(x=>x.new),.95),pairedMedianRatio:quant(pairs.map(x=>x.old/x.new),.5),pairs};
}
function check(){
 let comparisons=0;
 for(const seed of [20261221,20261222,20261223])for(const xs of Object.values(workloads(seed))){
  const expected=reference(xs);
  const variants=[xs,[...xs].reverse(),[...xs.filter((_,i)=>i%2===0),...xs.filter((_,i)=>i%2!==0)],[...xs,...xs.slice(0,24)]];
  for(const v of variants){assert.deepEqual(projectIntervals(v),expected);comparisons++;}
 }
 return comparisons;
}
function lifeRows(n){
 const z=[];
 for(let i=0;i<n;i++){
  const a={source:'codex',activation:'run-'+i,operation:'tool',epoch:'boot',session:'capture',installation:i%3?'one':'two',kind:'tool'};
  z.push({...a,id:'start-'+i,t:i*10,phase:'start'},{...a,id:'end-'+i,t:i*10+100,phase:'end'});
 }
 return [...z.reverse(),...z.slice(0,n>>2)];
}
function main(args){
 const unique=new Set(args);
 if(unique.has('--correctness-only')&&unique.size===1)return {exactComparisons:check()};
 if(args.length>2 || (args.length!==0&&!(args[0]==='--lifecycle-reference'&&args.length===2)))throw new TypeError('Use --correctness-only or --lifecycle-reference FILE');
 const results={exactComparisons:check(),node:process.version,platform:process.platform,arch:process.arch,cpu:os.cpus()[0]?.model??null,
 note:'Synthetic in-process projection. Interval comparison is against an exact rescan oracle (not old Tandem). Lifecycle comparison is against the clock-correct baseline with the sort optimization absent. No native/production latency or memory measurement.',
 interval:{}, lifecycle:{}};
 for(const [name,rows] of Object.entries(workloads(20261221)))results.interval[name]={spans:rows.length,...compare(reference,projectIntervals,rows)};
 if(args.length){const base=require(require('node:path').resolve(args[1])).project;
  for(const n of [8,64,512,1536]){const rows=lifeRows(n);results.lifecycle[n]={events:rows.length,...compare(base,lifecycle,rows)};}
 }
 return results;
}
if(require.main===module)console.log(JSON.stringify(main(process.argv.slice(2)),null,2));
module.exports={check,reference,workloads,lifeRows};
