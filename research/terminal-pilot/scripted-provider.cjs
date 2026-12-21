'use strict';
// Only for isolated, local protocol tests. Does not call models, launch commands, or write files.
// The optional built-in command is a constant read-free arithmetic/printf sent to the local CLI.
// Accept only test credentials. Never log request bodies, tool arguments, config or headers.
const http=require('node:http');
const zlib=require('node:zlib');
const assert=require('node:assert/strict');
const LIMIT=2*1024*1024;
const CALL='tandem-fixture-tool-1', MARKER='tandem-answer-42';
const FIXTURE_CMD="printf 'tandem-answer-%s' 42";
const USAGE={input_tokens:0,output_tokens:0,total_tokens:0,input_tokens_details:null,output_tokens_details:null};
function choose(tools, mode){
 const wanted=mode==='dynamic'?['tandem_fixture_ping']:['exec_command','shell_command','shell','tandem_fixture_ping'];
 const candidates=[];
 for(const t of Array.isArray(tools)?tools:[]){
  if(t?.type==='namespace'&&Array.isArray(t.tools)){
   for(const q of t.tools)if(q?.type==='function'&&typeof q.name==='string')candidates.push({name:q.name,namespace:t.name});
  }else if(t?.type==='function'&&typeof t.name==='string')candidates.push({name:t.name});
 }
 for(const name of wanted){
  const q=candidates.find(x=>x.name===name);
  if(q) return {...q,arguments:name==='exec_command'?{cmd:FIXTURE_CMD}:name==='shell_command'?{command:FIXTURE_CMD}:name==='shell'?{command:['printf','tandem-answer-%s','42']}:{}};
 }
 return null;
}
const event=(type,data)=>({type,...data});
const sse=(id,item)=>[event('response.created',{response:{id}}),event('response.output_item.done',{item}),event('response.completed',{response:{id,usage:USAGE}})].map(x=>'data: '+JSON.stringify(x)+'\n\n').join('');
async function startProvider({mode='builtin'}={}){
 if(!['builtin','dynamic'].includes(mode))throw Error('unknown fixture mode');
 let stage=0;const stats={requests:0,toolRequests:0,matchingToolOutputs:0,markerInOutput:false,finalResponses:0,rejected:0,toolKind:null};
 const server=http.createServer((req,res)=>{
  const deny=(code=400)=>{stats.rejected++;res.writeHead(code,{'Content-Type':'application/json'});res.end('{"error":{"message":"unsupported local fixture request"}}');};
  if(req.method!=='POST'||req.url!=='/v1/responses')return deny(404);
  if(req.headers.authorization && req.headers.authorization!=='Bearer tandem-fixture-only')return deny(403);
  let n=0,parts=[];
  req.on('data',d=>{n+=d.length;if(n<=LIMIT)parts.push(d);});
  req.on('error',()=>res.destroy());
  req.on('end',()=>{
   if(n>LIMIT)return deny(413);
   let body;
   try{let buf=Buffer.concat(parts);parts=[];const enc=req.headers['content-encoding'];if(enc==='gzip')buf=zlib.gunzipSync(buf,{maxOutputLength:LIMIT});else if(enc==='zstd'&&zlib.zstdDecompressSync)buf=zlib.zstdDecompressSync(buf,{maxOutputLength:LIMIT});else if(enc&&enc!=='identity')return deny(415);
    body=JSON.parse(buf.toString('utf8'));}catch{return deny();}
   stats.requests++;
   if(!Array.isArray(body?.input)||!body.stream)return deny();
   const send=(id,it)=>{res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-store'});res.end(sse(id,it));};
   if(stage===0){
    const q=choose(body.tools,mode);if(!q)return deny(422);
    stage=1;stats.toolRequests++;stats.toolKind=q.name;
    const item={type:'function_call',id:'fc_tandem_fixture',call_id:CALL,name:q.name,arguments:JSON.stringify(q.arguments)};
    if(q.namespace)item.namespace=q.namespace;
    return send('resp_tandem_step_one',item);
   }
   const o=body.input.find(x=>x?.type==='function_call_output'&&x.call_id===CALL);
   if(stage!==1||!o)return deny(409);
   stats.matchingToolOutputs++;stats.markerInOutput=JSON.stringify(o.output??'').includes(MARKER);
   stage=2;stats.finalResponses++;
   send('resp_tandem_step_two',{type:'message',role:'assistant',id:'msg_tandem_fixture',content:[{type:'output_text',text:'Local Tandem pilot complete.'}]});
  });
 });
 server.headersTimeout=4000;server.requestTimeout=8000;
 await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve);});
 return {baseUrl:'http://127.0.0.1:'+server.address().port+'/v1',stats,close:async()=>{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}};
}
module.exports={startProvider};
if(require.main===module)(async()=>{
 const p=await startProvider();
 try{
 const post=async(body,opts={})=>fetch(p.baseUrl+'/responses',{method:'POST',headers:{'content-type':'application/json',...opts},body:JSON.stringify(body)});
 assert.equal((await post({stream:true,input:[],tools:[]},{authorization:'Bearer not-a-fixture-value'})).status,403);
 const first=await post({stream:true,input:[],tools:[{type:'function',name:'exec_command'}]});
 assert.equal(first.status,200);assert.match(await first.text(),/function_call/);
 const second=await post({stream:true,input:[{type:'function_call_output',call_id:CALL,output:MARKER}],tools:[]});
 assert.equal(second.status,200);assert.match(await second.text(),/Local Tandem pilot complete/);
 assert.deepEqual([p.stats.toolRequests,p.stats.matchingToolOutputs,p.stats.markerInOutput,p.stats.finalResponses],[1,1,true,1]);
 assert.equal((await post({stream:true,input:[]})).status,409);
 console.log('PASS local scripted-provider HTTP contract and credential refusal; no native CLI exercised in this self-test');
 }finally{await p.close();}
})().catch(e=>{console.error(e.message);process.exitCode=1;});
