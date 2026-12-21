'use strict';
// Opt-in offline replay of one caller-supplied Codex exec stream, each frame stamped by its collector.
// Never launches or reads a harness, directories, configuration, or network. No raw payload emitted.
const {project}=require('./lifecycle.cjs');
const TOOL=new Set(['command_execution','mcp_tool_call','web_search']);
function summarize(lines) {
 if(!Array.isArray(lines)||lines.length>10000)throw Error('bounded frames required');
 const rows=[], aliases=new Map(), diagnostics={malformed:0,ignored:0}; let turn=-1,thread=false,open=false;
 const row=(id,t,phase,kind,operation)=>rows.push({id,t,phase,kind,operation,source:'codex-headless',activation:'t'+turn,session:'owner-supplied-stream',epoch:'capture',clock:'capture'});
 let last=-1;
 for(const f of lines){
   if(!f||!Number.isSafeInteger(f.at_ms)||f.at_ms<0||f.at_ms<last||typeof f.event!=='object'||f.event===null){diagnostics.malformed++;continue;}
   const t=f.at_ms, e=f.event;last=t;
   if(e.type==='thread.started'){if(thread)throw Error('one invocation per input');thread=true;continue;}
   if(!thread){diagnostics.malformed++;continue;}
   if(e.type==='turn.started'){
     if(open)throw Error('ambiguous turn start');
     turn++;open=true;row('turn',t,'start','run','turn');continue;
   }
   if(e.type==='turn.completed'||e.type==='turn.failed'){
     if(!open){diagnostics.malformed++;continue;}
     row('turn',t,'end','run','turn');open=false;continue;
   }
   if(!open){diagnostics.ignored++;continue;}
   const i=e.item;
   if(!['item.started','item.completed'].includes(e.type)||!i||!TOOL.has(i.type)){diagnostics.ignored++;continue;}
   if(typeof i.id!=='string'||!i.id.length||i.id.length>256){diagnostics.malformed++;continue;}
   const key=JSON.stringify([turn,i.id,i.type]);
   if(!aliases.has(key))aliases.set(key,'item'+aliases.size);
   const id=aliases.get(key);row(id,t,e.type==='item.started'?'start':'end','tool',id);
 }
 const x=project(rows); return {clockBasis:'collector receipt time, not provider compute time',
  toolInFlight:x.segments,elapsedEnvelopes:x.envelopes,humanActions:[],
  toolWallByClock:x.localClockUnion,invalidReceipts:x.invalidReceipts,incompleteOperations:x.incompleteOperations,
  ambiguousOperations:x.ambiguousOperations,diagnostics};
}
module.exports={summarize};
if(require.main===module){
 let size=0, text='';
 process.stdin.setEncoding('utf8').on('data',c=>{size+=Buffer.byteLength(c);if(size>8e6){process.stderr.write('input exceeds 8 MB\n');process.exit(2);}text+=c;});
 process.stdin.on('end',()=>{try{const xs=text.trim().split('\n').filter(Boolean).map(JSON.parse);console.log(JSON.stringify(summarize(xs),null,2));}catch{process.stderr.write('Cannot read a one-invocation timestamped JSONL capture.\n');process.exitCode=2;}});
}
