const {project}=require('./lifecycle.cjs');
function cases(project){
const e=(id,source,activation,t,phase,kind='tool',epoch='one')=>({id,source,activation,t,phase,kind,epoch});
const start=e('s','codex','root',1,'start'), stop=e('t','codex','root',9,'end');
const q=e('q','codex','root',10,'start','wait'), r=e('r','codex','root',13,'end','wait');
const asrt=(a,b)=>{if(JSON.stringify(a)!==JSON.stringify(b))throw Error(JSON.stringify({actual:a,wanted:b}));};
const p=xs=>project(xs,{nativeUiSources:['codex']});
const cases=[
 ['out-of-order and retry converge',()=>{asrt(p([stop,start,stop]),p([start,stop]));asrt(p([start,stop]).segments.map(x=>[x.start,x.end]),[[1,9]]);}],
 ['start to stop without tools is an envelope not execution',()=>{const z=p([e('a','claude','root',0,'start','run'),e('b','claude','root',20,'end','run')]);asrt([z.segments.length,z.envelopes.length],[0,1]);}],
 ['different epochs cannot be stitched',()=>asrt(p([start,{...stop,epoch:'two'}]).segments.length,0)],
 ['missing end does not accrue at now',()=>asrt(p([start]).segments.length,0)],
 ['conflict is local, quarantined, order independent',()=>{const z=p([start,stop,{...start,t:2},q,r]);asrt(z,p([r,q,{...start,t:2},stop,start]));asrt([z.segments.length,z.waits.length,z.invalidReceipts],[0,1,1]);}],
 ['parallel activations preserved but not added as wall time',()=>{const z=p([start,stop,e('s','claude','child',5,'start'),e('t','claude','child',12,'end')]);asrt([z.segments.length,z.localClockUnion],[2,[{installation:'local',clock:'local',epoch:'one',ms:11}]]);}],
 ['separate device clocks are not compared',()=>{const z=p([start,stop,{...e('s','claude','child',5,'start'),clock:'remote'}, {...e('t','claude','child',12,'end'),clock:'remote'}]);asrt(z.localClockUnion,[{installation:'local',clock:'local',epoch:'one',ms:8},{installation:'local',clock:'remote',epoch:'one',ms:7}]);}],
 ['machine resolution never creates a human action',()=>{const z=p([q,r,{...e('x','codex','root',11,'point','decision'),origin:'machine'},{...e('h','codex','root',11,'point','decision'),origin:'explicit',target:'proposal-2'}]);asrt(z.points.map(x=>x.id),['h']);}],
 ['parallel operations on same activation do not alias',()=>{let z=p([{...start,operation:'a'},{...stop,operation:'a'},{...start,id:'s2',t:2,operation:'b'},{...stop,id:'t2',t:10,operation:'b'}]);asrt(z.segments.length,2);}],
 ['one provider operation with competing boundaries abstains',()=>asrt(p([start,{...start,id:'s2',t:2},stop]).segments.length,0)],
 ['scope labels are not inherited across project changes',()=>asrt(p([{...start,project:'a'},{...stop,project:'b'}]).segments.length,0)],
 ['not retaining payload content',()=>asrt(JSON.stringify(p([{...start,prompt:'SENSITIVE'},stop])).includes('SENSITIVE'),false)]
]; cases.push(
 ['different provider sessions do not pair',()=>asrt(p([{...start,session:'aa'},{...stop,session:'bb'}]).segments.length,0)],
 ['same native ID may label different edge phases',()=>asrt(p([start,{...stop,id:'s'}]).segments.length,1)],
 ['allowlisted UI must attest point; headless cannot',()=>asrt(p([{...e('i','headless','root',1,'point','decision'),target:'proposal-2',origin:'explicit'}]).points.length,0)],
 ['private text in opaque-target field is not retained',()=>asrt(JSON.stringify(p([{...e('i','codex','root',1,'point','decision'),target:'/home/private-note',origin:'explicit'}])).includes('private-note'),false)],
 ['incomplete lifecycle has visible reason',()=>asrt(p([start]).incompleteOperations,1)],
 ['local names shared by two installations are not a shared clock',()=>{
   const z=p([start,stop,{...start,installation:'second'}, {...stop,installation:'second'}]);
   asrt(z.localClockUnion,[{installation:'local',clock:'local',epoch:'one',ms:8},{installation:'second',clock:'local',epoch:'one',ms:8}]);
 }],
 ['same source ids reused across sessions are independent',()=>asrt(p([start,stop,{...start,session:'other',t:3},{...stop,session:'other',t:8}]).segments.length,2)]
); return cases.map(([n,f])=>{try{f();return [n,true];}catch(e){return [n,false,e.message];}});}
const results=cases(project); for(const [n,ok,e] of results) console.log(ok?'PASS':'FAIL',n,e||''); if(results.some(x=>!x[1]))process.exitCode=1;
