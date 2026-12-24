'use strict';
const assert=require('node:assert/strict'),{test}=require('node:test');
const {projectIntervals:p}=require('./intervals.cjs');
const s=(kind,project,startMs,endMs)=>({kind,project,startMs,endMs});
const o=(interactionMs,unknownMs,agentWallMs,sharedMs,byProject)=>({interactionMs,unknownMs,agentWallMs,sharedMs,byProject});
test('no direct time is null, even when an overlapping agent timeline is known',()=>{
 assert.deepEqual(p([]),o(null,null,null,null,{}));
 assert.deepEqual(p([s('agent','a',0,10),s('agent','b',5,13)]),o(null,null,13,null,{}));
});
test('overlaps count once across time and remain unassigned across projects',()=>{
 assert.deepEqual(p([s('interaction','a',0,90),s('interaction','a',0,90),s('interaction','b',30,100)]),o(100,null,null,60,{a:30,b:10}));
});
test('scoped gaps cannot remove a different project; known time is not filled through silence',()=>{
 assert.deepEqual(p([s('interaction','a',0,12),s('interaction','b',4,8),s('gap','a',1,11),s('gap','c',5,7)]),o(6,6,null,0,{a:2,b:4}));
 assert.deepEqual(p([s('interaction','a',1,3),s('interaction','a',11,12),s('gap',null,5,6)]),o(3,1,null,0,{a:3}));
});
test('global gap does not affect agent wall; zero qualifying time does not mean zero work',()=>{
 assert.deepEqual(p([s('interaction','a',1,8),s('gap',null,0,9),s('agent','a',0,9)]),o(0,9,9,0,{a:0}));
});
test('sparse, invalid and overlapping boundary times stay exact',()=>{
 const m=Number.MAX_SAFE_INTEGER;
 assert.deepEqual(p([s('interaction','a',0,m),s('gap',null,m-3,m-1),s('agent','a',m-2,m),s('interaction','b',m-1,m)]),o(m-2,2,2,1,{a:m-3,b:0}));
 for(const bounds of [[-1,2],[0,0],[1,0],[0,NaN],[0,Infinity],[0,m+1],[0.5,1]])assert.throws(()=>p([s('interaction','a',...bounds)]));
 assert.deepEqual(p([s('interaction','__proto__',0,1)]),o(1,null,null,0,{['__proto__']:1}));
});
function tiny(spans) {
 const human=spans.filter(x=>x.kind==='interaction'), gaps=spans.filter(x=>x.kind==='gap'), agents=spans.filter(x=>x.kind==='agent'), keys=[...new Set(human.map(x=>x.project))];
 const counts=Object.fromEntries(keys.map(k=>[k,0]));
 let h=0,g=0,a=0,b=0;
 for(let t=0;t<Math.max(0,...spans.map(x=>x.endMs));t++){
  const live=x=>x.startMs<=t&&t<x.endMs;
  const ok=keys.filter(k=>human.some(x=>x.project===k&&live(x))&&!gaps.some(x=>(x.project===null||x.project===k)&&live(x)));
  h+=Number(ok.length>0);g+=Number(ok.length===0&&gaps.some(live));a+=Number(agents.some(live));b+=Number(ok.length>1);
  if(ok.length===1)counts[ok[0]]++;
 }
 return o(human.length?h:null,gaps.length?g:null,agents.length?a:null,human.length?b:null,counts);
}
test('768 independent tiny histories match across original, replayed, and partitioned spans',()=>{
 let state=732704129;const rand=n=>{state=(Math.imul(state,1664525)+1013904223)>>>0;return Math.floor(state/4294967296*n);};
 const kinds=['interaction','gap','agent'],keys=['core','doc','web','__proto__','constructor'];
 for(let i=0;i<768;i++){
  const spans=Array.from({length:rand(36)},()=>{const k=kinds[rand(3)],project=k==='gap'&&rand(2)===0?null:keys[rand(5)],start=rand(21);return s(k,project,start,start+1+rand(8));});
  const expected=tiny(spans);
  assert.deepEqual(p(spans),expected);
  assert.deepEqual(p([...spans].reverse().concat(spans)),expected);
  assert.deepEqual(p(spans.flatMap(x=>x.endMs-x.startMs<2?[x]:[{...x,endMs:x.startMs+1},{...x,startMs:x.startMs+1}])),expected);
 }
});
