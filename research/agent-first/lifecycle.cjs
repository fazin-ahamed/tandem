function project(rows, options={}) {
 const uiSources=new Set(options.nativeUiSources??[]);
 const ids=new Map(), bad=new Set(), touched=new Map(), groups=new Map();
 const alias=x=>typeof x==='string' && /^[a-z][a-z0-9_-]{0,63}$/.test(x);
 const kinds=new Set(['tool','run','wait','decision']);
 const key=(...a)=>JSON.stringify(a);
 const order=(a,b)=>a<b?-1:a>b?1:0;
 let malformedReceipts=0, excludedActionPoints=0;
 for(const v of rows) {
   const {source,id,activation,t,phase,kind,epoch,clock='local',operation='default',project=null,session='fixture',installation='local'}=v;
   if(![source,id,activation,epoch,clock,operation,session,installation].every(alias) || (project!==null&&!alias(project)) || !Number.isSafeInteger(t) || t<0 || !kinds.has(kind)) {malformedReceipts++; continue;}
   if(kind==='decision'?phase!=='point':!['start','end'].includes(phase)) {malformedReceipts++; continue;}
   const target=alias(v.target)?v.target:null;
   const origin=v.origin==='explicit'?'explicit':'unknown';
   const identity=key(installation,clock,source,epoch,session,id,phase);
   const group=key(installation,clock,source,epoch,session,activation,kind,operation);
   const row={source,id,activation,t,phase,kind,epoch,clock,operation,project,session,installation,origin,target};
   const prev=ids.get(identity);
   if(prev && key(prev.row)!==key(row)) bad.add(identity);
   if(!prev)ids.set(identity,{row,group});
   if(!touched.has(identity))touched.set(identity,new Set());
   touched.get(identity).add(group);
 }
 const contaminated=new Set();
 for(const id of bad)for(const g of touched.get(id))contaminated.add(g);
 const out={segments:[],envelopes:[],waits:[],points:[],localClockUnion:[],invalidReceipts:bad.size,malformedReceipts,incompleteOperations:0,ambiguousOperations:0,excludedActionPoints:0};
 for(const [id,{row,group}] of ids){
   if(bad.has(id) || contaminated.has(group)) continue;
   if(row.kind==='decision'){
      if(row.origin==='explicit' && row.target && uiSources.has(row.source))out.points.push(row);
      else excludedActionPoints++;
      continue;
   }
   if(!groups.has(group))groups.set(group,[]);
   groups.get(group).push(row);
 }
 for(const [g,rs] of groups){
   if(rs.length!==2){if(rs.length===1)out.incompleteOperations++;else out.ambiguousOperations++;continue;}
   const a=rs.find(x=>x.phase==='start'), b=rs.find(x=>x.phase==='end');
   if(!a || !b || a.t>=b.t || a.project!==b.project){out.ambiguousOperations++;continue;}
   const {source,activation,operation,clock,epoch,project,session,installation}=a;
   const x={source,activation,operation,clock,epoch,project,session,installation,start:a.t,end:b.t};
   out[a.kind==='tool'?'segments':a.kind==='wait'?'waits':'envelopes'].push(x);
 }
 const stable=(a,b)=>order(key(a),key(b));
 for(const lane of [out.segments,out.envelopes,out.waits,out.points]){
   if(lane.length<128){lane.sort(stable);continue;}
   // Keep the same byte order, but stringify once per row on large captures.
   const decorated=lane.map(row=>({row,sortKey:key(row)}));
   decorated.sort((a,b)=>order(a.sortKey,b.sortKey));
   for(let i=0;i<lane.length;i++)lane[i]=decorated[i].row;
 }
 const domains=new Map();
 for(const s of out.segments){
   const d=key(s.installation,s.clock,s.epoch);
   if(!domains.has(d))domains.set(d,[]);
   domains.get(d).push([s.start,s.end]);
 }
 for(const [domain,ints] of [...domains].sort((a,b)=>order(a[0],b[0]))){
   let ms=0,end=-1;
   for(const [a,b] of ints.sort((u,v)=>u[0]-v[0]||u[1]-v[1])){
     if(b>end){ms+=b-Math.max(a,end);end=b;}
   }
   const [installation,clock,epoch]=JSON.parse(domain);
   out.localClockUnion.push({installation,clock,epoch,ms});
 }
 out.excludedActionPoints=excludedActionPoints;
 return out;
}
module.exports={project};
