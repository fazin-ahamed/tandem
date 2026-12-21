// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const {openSync,closeSync,fstatSync,readSync}=require('node:fs');
const MAX=2_000_000;
const TIME=x=>Number.isSafeInteger(x)&&x>=0&&x<=7*86400000;
function sorted(input){
 if(!Array.isArray(input))return [];
 if(input.length>8192)throw Error('too many preview intervals');
 return input.map(x=>{
  if(!x||!TIME(x.start)||!TIME(x.end)||x.start>=x.end)throw Error('invalid preview boundary');
  return [x.start,x.end,x.outcome==='failed'?'failed':null];
 }).sort((a,b)=>a[0]-b[0]||a[1]-b[1]);
}
function explain(report){
 if(!report||report.officialMinutesChanged!==0)throw Error('not a Tandem shadow preview');
 const turns=sorted(report.turnWindows??report.elapsedWindows), tools=sorted(report.toolWindows), waits=sorted(report.approvalWindows);
 const all=[...turns,...tools,...waits];const base=all.length?Math.min(...all.map(r=>r[0])):0;
 const ms=t=>(t-base)+' ms';
 const result=['Tandem | private activity preview','Times are local receipt offsets, not CPU or human work.'];
 const events=[...turns.map(r=>['Agent open',r]),...tools.map(r=>[r[2]==='failed'?'Tool in flight (failed)':'Tool in flight',r]),...waits.map(r=>['Approval pending',r])]
  .sort((a,b)=>a[1][0]-b[1][0]||a[1][1]-b[1][1]||a[0].localeCompare(b[0]));
 for(const [name,[start,end]] of events.slice(0,32))result.push(name+': '+ms(start)+' to '+ms(end));
 if(events.length>32)result.push((events.length-32)+' additional matched windows.');
 if(!events.length)result.push('No matched agent or tool boundaries were observed.');
 const missing=(report.missingBoundaries??0)+(report.ambiguousReceipts??0);
 if(!Number.isSafeInteger(missing)||missing<0)throw Error('invalid preview counts');
 if(missing||report.truncated)result.push('Incomplete or conflicting evidence is not counted as a duration ('+missing+' observed issues'+(report.truncated?', capture capped':'')+').');
 const points=Array.isArray(report.humanActionPoints)?report.humanActionPoints.length:0;
 result.push(points?'Local action points observed: '+points+'. Human duration not inferred.':'Human work duration not observed.');
 result.push('Official minutes changed: 0.');
 return result.join('\n')+'\n';
}
module.exports={explain};
if(require.main===module){
 let fd;
 try{
  if(process.argv.length!==3)throw Error('one file required');
  fd=openSync(process.argv[2],'r');const st=fstatSync(fd);
  if(!st.isFile()||st.size>MAX)throw Error('not a bounded local preview');
  const b=Buffer.alloc(st.size);const n=readSync(fd,b);
  if(n!==st.size)throw Error('preview changed during read');
  const data=JSON.parse(b.toString('utf8'));process.stdout.write(explain(data?.summary??data));
 }catch{console.error('Usage: node explain.cjs LOCAL_TANDEM_PREVIEW.json');process.exitCode=2;}
 finally{if(fd!==undefined)closeSync(fd);}
}
