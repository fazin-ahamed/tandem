// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const {spawn}=require('node:child_process');
const {Transform}=require('node:stream');
const {StringDecoder}=require('node:string_decoder');
const {writeFileSync}=require('node:fs');
const {performance}=require('node:perf_hooks');
const {Capture}=require('./terminal.cjs');

// Transparent observer of ONE caller-owned stdio process. No global hooks. Child stdout stays
// the client's protocol stream; the sidecar file contains the allowlisted projection only.
function tap(onFrame,max=2_000_000){
 const decoder=new StringDecoder('utf8');let line='',skip=false;
 return new Transform({transform(chunk,encoding,done){
   for(const part of decoder.write(chunk).split(/(?<=\n)/)){
     if(!skip && line.length+part.length<=max) line+=part;
     else {line='';skip=true;}
     if(part.endsWith('\n')){
       if(!skip){let x;try{x=JSON.parse(line);}catch{} if(x)onFrame(x);}
       line='';skip=false;
     }
   }
   done(null,chunk);
 }});
}
function proxy({binary,args,out,input=process.stdin,output=process.stdout,diagnostics=process.stderr}){
 const cap=new Capture({enabled:true});const child=spawn(binary,args,{stdio:['pipe','pipe','pipe']});
 let discarded=false,listenThread=null, skippedOtherThreads=0, outputWritten=false;
 const observer=tap(frame=>{
   if(frame.method==='turn/started' && listenThread===null && typeof frame.params?.threadId==='string')listenThread=frame.params.threadId;
   if(!listenThread || frame.params?.threadId!==listenThread){
     if(frame.method==='turn/started')skippedOtherThreads++;
     return;
   }
   cap.observe(frame,Math.max(0,Math.floor(performance.now())));
 });
 input.pipe(child.stdin);child.stdout.pipe(observer).pipe(output,{end:false});child.stderr.pipe(diagnostics,{end:false});
 child.stdin.on('error',e=>{if(e.code!=='EPIPE')discarded=true;});
 observer.on('error',()=>{discarded=true;});
 child.on('error',()=>{discarded=true;});
 const done=new Promise((resolve,reject)=>child.on('close',(code,signal)=>{
    input.unpipe(child.stdin);
    try{
      if(code===0&&!discarded){
        const summary={...cap.summary(),scope:'first turn thread in this single owned app-server invocation',skippedOtherThreads};
        writeFileSync(out,JSON.stringify(summary,null,2)+'\n',{flag:'wx',mode:0o600});
        outputWritten=true;
      }
      resolve({code:code??1,signal,outputWritten});
    }catch(e){reject(e);}
 }));
 return {done,discard(){discarded=true;cap.withdraw();child.kill();}};
}
module.exports={proxy,tap};
if(require.main===module){
 const [opt1,opt2,out,...rest]=process.argv.slice(2);
 const args=rest.length?rest:['app-server','--listen','stdio://'];
 if(opt1!=='--capture-first-thread'||opt2!=='--out'||!out||out==='-'||args[0]!=='app-server'||(args.length!==1 && (args.length!==3||args[1]!=='--listen'||args[2]!=='stdio://'))){
   console.error('Usage: node proxy.cjs --capture-first-thread --out NEW_LOCAL_FILE [app-server --listen stdio://]');
   process.exitCode=2;
 }else{
   const p=proxy({binary:process.env.TANDEM_CODEX_BINARY||'codex',args,out});
   const cancel=()=>p.discard();
   process.once('SIGINT',cancel);process.once('SIGTERM',cancel);
   p.done.then(r=>{
      process.removeListener('SIGINT',cancel);process.removeListener('SIGTERM',cancel);
      process.exitCode=r.code;
   },()=>{
      process.removeListener('SIGINT',cancel);process.removeListener('SIGTERM',cancel);
      console.error('Tandem did not write the preview. Choose a new local output filename.');
      process.exitCode=1;
   });
 }
}
