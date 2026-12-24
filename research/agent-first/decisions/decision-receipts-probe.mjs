// Standalone synthetic design probe, not production code. No I/O or third-party dependencies.
function summarize(rows){
  // Contract: inputs are opt-in, generated, adapter-normalized metadata. origin and scope must be assigned by a trusted local adapter, not a provider's free text or a self-asserted actor label.
  const idmap=new Map, clashes=new Set, safeKinds=new Set(["offer","choice","check","automatic","presence"]), choices=new Set(["redirect","retry-different","request-review","reject","accept","approve","stop"]);
  for(const e of rows){if(!e||!safeKinds.has(e.kind)||!Number.isSafeInteger(e.seq)||e.seq<0||!["ns","epoch","caseId","revision","id","clock"].every(k=>typeof e[k]==="string"&&e[k].length))continue;const k=JSON.stringify([e.ns,e.epoch,e.id]); const v=JSON.stringify(Object.keys(e).sort().map(key=>[key,e[key]]));if(idmap.has(k)&&idmap.get(k)[1]!==v)clashes.add(k);else idmap.set(k,[e,v]);}
  const es=[...idmap.entries()].filter(([k])=>!clashes.has(k)).map(([,x])=>x[0]);
  const lookup=(e,id)=>{const k=JSON.stringify([e.ns,e.epoch,id]);return clashes.has(k)?undefined:idmap.get(k)?.[0]};
  const follows=(e,p)=>p&&e.clock===p.clock&&e.seq>p.seq&&e.caseId===p.caseId&&e.revision===p.revision;
  const offerOf=e=>{const p=lookup(e,e.parent);return follows(e,p)&&p.kind==="offer"&&p.audience==="operator"?p:undefined};
  const offerKey=p=>JSON.stringify([p.ns,p.epoch,p.id]);
  const opens=es.filter(e=>e.kind==="offer"&&e.audience==="operator"); const linked=new Map;const unbound=new Set;const results=new Map;
  for(const e of es){if(e.kind!=="choice"||!choices.has(e.act))continue;const p=offerOf(e);if(!p||e.origin!=="direct-control"){unbound.add(offerKey(e));continue;}const k=offerKey(p); const set=linked.get(k)??new Set;set.add(e.act);linked.set(k,set);}
  for(const e of es){if(e.kind!=="check"||!["pass","fail","stopped","ran-unknown"].includes(e.result)||e.source!=="verified-runner")continue;const decision=lookup(e,e.parent);if(!follows(e,decision)||decision.kind!=="choice"||decision.origin!=="direct-control"||!choices.has(decision.act))continue;
    const p=offerOf(decision);if(!p||typeof e.target!=="string"||!e.target||e.target!==decision.target||!e.run||e.run!==decision.childRun)continue;
    const k=offerKey(p);const s=results.get(k)??new Set;s.add(e.result);results.set(k,s);}
  const touched=[...linked.keys()].sort();return {observedOpportunities:opens.length,withAtLeastOneBoundDecision:touched.length,decisions:touched.map(k=>[k,[...linked.get(k)].sort()]),checkObservations:[...results.keys()].sort().map(k=>[k,[...results.get(k)].sort()]),unboundObservations:unbound.size,identityConflicts:clashes.size,additionalHumanMs:0};}
function runCases(summarize){
  const row=(kind,id,seq,body={})=>({kind,id,seq,ns:"device1:adapter1:project1",clock:"boot1",epoch:"consent1",caseId:"case1",revision:"rev1",...body});const a=row("offer","a",1,{audience:"operator"}),b=row("choice","b",2,{act:"redirect",origin:"direct-control",parent:"a",target:"build",childRun:"run1"}),c=row("check","c",3,{source:"verified-runner",parent:"b",run:"run1",target:"build",result:"fail"});
  const eq=(a,b)=>JSON.stringify(a)===JSON.stringify(b); let checks=0; const assert=(ok,n)=>{if(!ok)throw Error(n);checks++};
  const base=summarize([a,b,c]); assert(base.withAtLeastOneBoundDecision===1,"one choice");assert(base.checkObservations.length===1,"failed check preserved");assert(base.additionalHumanMs===0,"no hours");assert(summarize([a,b]).withAtLeastOneBoundDecision===1,"unfinished choices preserved");
  for(const o of ["provider-role-user","desktop-key","policy","background-bot","tty-open","focus","unknown"]){const x=summarize([a,{...b,origin:o},c]);assert(x.withAtLeastOneBoundDecision===0&&x.unboundObservations===1&&x.checkObservations.length===0,"origin "+o);}
  for(const o of [{epoch:"consent2"},{clock:"boot2"},{ns:"device2:adapter1:project1"},{ns:"device1:adapter1:project2"},{revision:"rev2"},{caseId:"case2"},{parent:"orphan"},{seq:1}]){const x=summarize([a,{...b,...o},c]);assert(x.withAtLeastOneBoundDecision===0&&x.checkObservations.length===0,"isolation "+JSON.stringify(o));}
  for(const o of [{source:"model-output"},{result:"solved"},{parent:"other"},{run:"other"},{target:"unrelated"},{clock:"boot2"},{epoch:"consent2"},{revision:"next"},{seq:2}])assert(!summarize([a,b,{...c,...o}]).checkObservations.length,"false linkage "+JSON.stringify(o));
  for(const o of ["pass","fail","stopped","ran-unknown"]){const x=summarize([a,b,{...c,result:o}]);assert(x.withAtLeastOneBoundDecision===1&&x.checkObservations[0][1][0]===o&&x.additionalHumanMs===0,"outcome symmetry "+o);}
  assert(eq(base,summarize([a,a,b,b,c,c])),"exact duplicates");const mixed=summarize([a,b,{...b,act:"accept"},c]);assert(mixed.identityConflicts===1&&!mixed.withAtLeastOneBoundDecision&&!mixed.checkObservations.length,"conflicting choice quarantined");
  const conflict=summarize([a,{...a,revision:"rev2"},b,c]);assert(conflict.identityConflicts===1&&!conflict.withAtLeastOneBoundDecision,"conflicting opportunity");
  const rows=[a,b,c];let seed=177;const random=n=>{seed=(Math.imul(seed,1664525)+1013904223)>>>0;return seed%n};
  for(let j=0;j<512;j++){const noise=rows.slice();for(let i=0;i<random(22);i++)noise.push({...rows[random(3)]});for(let i=0;i<12;i++)noise.push(row("automatic","bot"+i,random(10000),{parent:"a",depth:i}));for(let i=noise.length-1;i;i--){const k=random(i+1);[noise[i],noise[k]]=[noise[k],noise[i]];}assert(eq(base,summarize(noise)),"reorder/agent noise "+j);}
  const multi=summarize([a,b,{...b,id:"b1"},{...b,id:"b2",act:"request-review"}]);assert(multi.withAtLeastOneBoundDecision===1&&multi.decisions[0][1].length===2,"one opportunity across repeated steering, distinct verbs preserved");
  const edits=summarize([a,b,c,row("presence","p",600000,{actor:"user"}),row("automatic","h",610000,{actor:"user"})]);assert(eq(base,edits),"AFK vs quiet identical");return {assertions:checks,seededMetamorphicTraces:512,example:base};}
console.log(JSON.stringify(runCases(summarize),null,2))
