// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const {Writable}=require('node:stream');
const {pipeline}=require('node:stream/promises');
const {writeFileSync}=require('node:fs');
const {performance}=require('node:perf_hooks');
const {tap}=require('./proxy.cjs');
const {project}=require('../agent-first/lifecycle.cjs');
class PiCapture {
 #rows=[];#ids=new Map();#outcomes=new Map();#state='waiting-for-agent';#last=-1;#base=0;#excluded=0;#truncated=false;
 observe(frame,t){
   if(!frame||!Number.isSafeInteger(t)||t<0||t<this.#last||this.#truncated)return;
   this.#last=t;
   if(!['agent_start','agent_end','tool_execution_start','tool_execution_end'].includes(frame.type))return;
   if(this.#state==='complete'){if(frame.type==='agent_start')this.#excluded++;return;}
   const add=(id,phase,kind)=>{
     if(this.#rows.length>=4096){this.#truncated=true;return;}
     this.#rows.push({id,phase,kind,t:t-this.#base,source:'pi-terminal',activation:'agent',session:'invocation',operation:id,epoch:'receipt',clock:'capture'});
   };
   if(frame.type==='agent_start'){
     if(this.#state!=='waiting-for-agent')return;
     this.#state='collecting';this.#base=t;add('agent','start','run');return;
   }
   if(this.#state!=='collecting')return;
   if(frame.type==='agent_end'){add('agent','end','run');this.#state='complete';return;}
   if(typeof frame.toolCallId!=='string'||frame.toolCallId.length<1||frame.toolCallId.length>256)return;
   if(!this.#ids.has(frame.toolCallId))this.#ids.set(frame.toolCallId,'tool'+this.#ids.size);
   const id=this.#ids.get(frame.toolCallId);
   if(frame.type==='tool_execution_end'&&typeof frame.isError==='boolean'){
     const v=frame.isError?'failed':'completed';
     this.#outcomes.set(id,this.#outcomes.has(id)&&this.#outcomes.get(id)!==v?'unknown':v);
   }
   add(id,frame.type==='tool_execution_start'?'start':'end','tool');
 }
 summary(){
   const z=project(this.#rows);
   return {scope:'first Pi agent invocation from this owner-supplied JSON stream',coverage:this.#state,
     toolWindows:z.segments.map(x=>({...x,outcome:this.#outcomes.get(x.operation)||'unknown'})),elapsedWindows:z.envelopes,humanActionPoints:[],missingBoundaries:z.incompleteOperations,
     ambiguousReceipts:z.ambiguousOperations+z.invalidReceipts,additionalInvocationsSkipped:this.#excluded,
     truncated:this.#truncated,timingBasis:'local observer receipt time; in-flight is not CPU time',officialMinutesChanged:0};
 }
}
async function main(){
 const [capture,outFlag,out,...rest]=process.argv.slice(2);
 if(capture!=='--capture-first-run'||outFlag!=='--out'||!out||out==='-'||rest.length)throw Error('Use --capture-first-run --out NEW_PRIVATE_FILE');
 const cap=new PiCapture();
 await pipeline(process.stdin,tap(x=>cap.observe(x,Math.floor(performance.now()))),new Writable({write(x,enc,cb){cb();}}));
 writeFileSync(out,JSON.stringify(cap.summary(),null,2)+'\n',{flag:'wx',mode:0o600});
}
module.exports={PiCapture};
if(require.main===module)main().catch(()=>{console.error('No preview written. Use --capture-first-run --out NEW_PRIVATE_FILE.');process.exitCode=1;});
