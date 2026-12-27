// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
// Tandem cloud pilot. Real Pi CLI; scripted loopback provider, no inference, no credentials,
// no user files. The provider asks only for the read of one synthetic fixture file.
// Standard output contains only aggregates unless the caller requests allowlisted frames.
const http=require('node:http'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn}=require('node:child_process'),{randomUUID}=require('node:crypto'),{createInterface}=require('node:readline');
const {performance}=require('node:perf_hooks');
const MODEL='tandem-local', CALL='call_tandem_read', FILENAME='synthetic-fixture.txt', MAX=2e6;
function startChat(expected){
 const stats={requests:0,toolRequests:0,matchingToolOutputs:0,markerInOutput:false,finalResponses:0,rejected:0};
 let stage=0;
 const server=http.createServer((req,res)=>{
   const deny=code=>{stats.rejected++;res.writeHead(code,{'content-type':'application/json'});res.end('{"error":{"message":"unsupported fixture request"}}');};
   if(req.method!=='POST'||req.url!=='/v1/chat/completions')return deny(404);
   if(req.headers.authorization!=='Bearer tandem-fixture-only')return deny(403);
   let bytes=0,parts=[];req.on('data',c=>{bytes+=c.length;if(bytes<=MAX)parts.push(c);});
   req.on('end',()=>{
     if(bytes>MAX)return deny(413);
     let b;try{b=JSON.parse(Buffer.concat(parts));}catch{return deny(400);}parts=[];
     stats.requests++;
     if(b.model!==MODEL||b.stream!==true||!Array.isArray(b.messages))return deny(400);
     const make=(delta,finish=null)=>({id:'chatcmpl_tandem_'+stage,object:'chat.completion.chunk',created:1,model:MODEL,choices:[{index:0,delta,finish_reason:finish}],...(finish ? {usage:{prompt_tokens:6,completion_tokens:2,total_tokens:8}} : {})});
     const send=chunks=>{res.writeHead(200,{'content-type':'text/event-stream','cache-control':'no-store'});res.end(chunks.map(x=>'data: '+JSON.stringify(x)+'\n\n').join('')+'data: [DONE]\n\n');};
     if(stage===0){
       const read=(b.tools||[]).find(t=>t?.type==='function'&&t.function?.name==='read');
       if(!read)return deny(422);
       stats.toolRequests++;stage=1;
       return send([make({role:'assistant',content:null,tool_calls:[{index:0,id:CALL,type:'function',function:{name:'read',arguments:JSON.stringify({path:FILENAME})}}]}),make({},'tool_calls')]);
     }
     const result=b.messages.find(x=>x.role==='tool'&&x.tool_call_id===CALL);
     if(stage!==1||!result)return deny(409);
     stats.matchingToolOutputs++;stats.markerInOutput=JSON.stringify(result.content).includes(expected);stage=2;stats.finalResponses++;
     send([make({role:'assistant',content:'Fixture finished.'}),make({},'stop')]);
   });req.on('error',()=>res.destroy());
 });
 server.headersTimeout=4000;server.requestTimeout=8000;
 return new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',()=>resolve({baseUrl:'http://127.0.0.1:'+server.address().port+'/v1',stats,async close(){server.closeAllConnections();await new Promise(r=>server.close(r));}}));});
}
async function runPi(onFrame=()=>{}, opts={}){
 const bin=opts.binary||'pi', tmp=fs.mkdtempSync(path.join(os.tmpdir(),'tandem-pi-fixture-'));
 const home=path.join(tmp,'home'),work=path.join(opts.prepare ? home : tmp,'work'),agent=path.join(tmp,'config');
 const marker='fixture-reached-'+randomUUID(), expected=new Set(['agent_start','agent_end','turn_start','turn_end','tool_execution_start','tool_execution_end']);
 let provider,proc,timer;const counts={},diagnostics=[],failureLabels=new Set();let dispatchError;
 try{
   for(const d of [home,work,agent])fs.mkdirSync(d,{mode:0o700});if(!opts.missingFile)fs.writeFileSync(path.join(work,FILENAME),marker+'\n',{mode:0o600});
   provider=await startChat(marker);const {baseUrl}=provider;
   const models={providers:{'tandem-fixture':{baseUrl,api:'openai-completions',apiKey:'tandem-fixture-only',models:[{id:MODEL,name:'Tandem local fixture',reasoning:false,input:['text'],contextWindow:32768,maxTokens:256,cost:{input:0,output:0,cacheRead:0,cacheWrite:0}}]}}};
   fs.writeFileSync(path.join(agent,'models.json'),JSON.stringify(models),{mode:0o600});
   const env={PATH:process.env.PATH,HOME:home,PI_CODING_AGENT_DIR:agent,PI_OFFLINE:'1',PI_SKIP_VERSION_CHECK:'1',LANG:'C.UTF-8',TMPDIR:tmp,TERM:'dumb',NO_COLOR:'1'};
   for(const k of ['HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','http_proxy','https_proxy','all_proxy'])env[k]='http://127.0.0.1:9';
   env.NO_PROXY=env.no_proxy='localhost,127.0.0.1,::1';
   const args=['--mode','json','--no-session','--no-extensions','--no-skills','--no-prompt-templates','--no-themes','--no-context-files','--no-mcp','--offline','--tools','read','--provider','tandem-fixture','--model',MODEL,'--api-key','tandem-fixture-only','--thinking','off','Local protocol fixture.'];
   if (opts.prepare) {
     const extension = opts.prepare({work,home,agent,env});
     args.unshift("--extension",extension);
   }
   proc=spawn(bin,args,{cwd:work,env,stdio:['ignore','pipe','pipe']});
   const start=performance.now();let validLines=0;
   createInterface({input:proc.stdout}).on('line',line=>{
    if(line.length>MAX){failureLabels.add('oversize output');return;}
    let o;try{o=JSON.parse(line);}catch{failureLabels.add('non-JSON stdout');return;}validLines++;
    if(!expected.has(o?.type))return;
    counts[o.type]=(counts[o.type]||0)+1;
    const f={type:o.type};
    if(o.type==='tool_execution_start'||o.type==='tool_execution_end'){
      if(typeof o.toolCallId==='string'&&o.toolCallId.length<128)f.toolCallId=o.toolCallId;
      f.toolName=o.toolName==='read'?'read':'other';
      if(typeof o.isError==='boolean')f.isError=o.isError;
    }
    try{onFrame(f,Math.max(0,Math.round(performance.now()-start)));}catch(e){dispatchError=e;proc.kill('SIGTERM');}
   });
   createInterface({input:proc.stderr}).on('line',s=>{for(const k of ['unknown option','model not found','connection','unsupported','no models','no api key','module not found','librar','usage:','error','failed','timeout','unknown tool','unknown provider'])if(s.toLowerCase().includes(k)&&!diagnostics.includes(k))diagnostics.push(k);});
   timer=setTimeout(()=>proc.kill('SIGTERM'),45000);
   const status=await new Promise((ok,no)=>{proc.once('error',no);proc.once('close',(code,signal)=>ok({code,signal}));});
   if(dispatchError)throw dispatchError;
   opts.inspect?.({work,home,agent,env});
   return {status,counts,validLines,diagnostics,failureLabels:[...failureLabels],provider:{...provider.stats}};
 }finally{clearTimeout(timer);if(proc?.exitCode===null&&proc?.signalCode===null)proc.kill('SIGTERM');if(provider)await provider.close();fs.rmSync(tmp,{recursive:true,force:true});}
}
module.exports={startChat,runPi};
if(require.main===module)runPi(()=>{},{binary:process.argv[2]||'pi'}).then(r=>{console.log(JSON.stringify(r));if(r.status.code!==0||!r.provider.markerInOutput||r.counts.tool_execution_end!==1||r.counts.agent_end!==1)process.exitCode=1;}).catch(e=>{console.error('Pi fixture failed:',e.code||e.name);process.exitCode=1;});
