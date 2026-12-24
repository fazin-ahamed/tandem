'use strict';
// This runs a real Codex binary with an entirely scripted local model endpoint.
// Never points at a remote model, signs in, reads the owner's state, or emits raw envelopes.
const assert=require('node:assert/strict');
const {spawn,spawnSync}=require('node:child_process');
const {mkdtempSync,mkdirSync,rmSync,writeFileSync}=require('node:fs');
const {createInterface}=require('node:readline');
const {join}=require('node:path');
const {tmpdir}=require('node:os');
const {performance}=require('node:perf_hooks');
const {startProvider}=require('./scripted-provider.cjs');
const {Capture}=require('./terminal.cjs');

async function run(){
 if(process.argv[2]!=='--run-loopback-fixture')throw Error('explicit opt-in required: --run-loopback-fixture');
 process.umask(0o077);
 const bin=process.env.TANDEM_CODEX_BINARY||'codex';
 const tmp=mkdtempSync(join(tmpdir(),'tandem-terminal-pilot-'));
 const home=join(tmp,'home'),codexHome=join(tmp,'codex'),cwd=join(tmp,'project'),runtime=join(tmp,'runtime');
 for(const d of [home,codexHome,cwd,runtime])mkdirSync(d,{mode:0o700});
 const p=await startProvider({mode:'builtin'});
 let child,timeout;
 try{
   assert.equal(new URL(p.baseUrl).hostname,'127.0.0.1');
   const env={HOME:home,XDG_RUNTIME_DIR:runtime,CODEX_HOME:codexHome,PATH:process.env.PATH,LANG:'C.UTF-8',TERM:'dumb',RUST_LOG:'off'};
   const version=spawnSync(bin,['--version'],{cwd,env,encoding:'utf8',timeout:5000}).stdout?.trim()||'unavailable';
   writeFileSync(join(codexHome,'config.toml'),[
     'model="tandem-fixture"','model_provider="tandem-fixture"','approval_policy="never"','sandbox_mode="read-only"',
     'check_for_update_on_startup=false','[analytics]','enabled=false','[feedback]','enabled=false',
     '[model_providers.tandem-fixture]','name="Tandem loopback fixture"', 'base_url='+JSON.stringify(p.baseUrl),
     'wire_api="responses"','requires_openai_auth=false','supports_websockets=false','request_max_retries=0','stream_max_retries=0',
     '',
   ].join('\n'),{mode:0o600});
   child=spawn(bin,['app-server','--listen','stdio://'],{cwd,env,stdio:['pipe','pipe','pipe']});
   child.stderr.resume();
   const rl=createInterface({input:child.stdout,crlfDelay:Infinity});const cap=new Capture({enabled:true});
   const seen=new Map();let done, fail, protocolError, exitCode=null;
   const end=new Promise((resolve,reject)=>{done=resolve;fail=reject;});
   const write=x=>child.stdin.write(JSON.stringify(x)+'\n');
   const request=(id,method,params)=>write({id,method,params});
   let threadId=null;
   child.on('error',fail);
   child.stdin.on('error',fail);
   child.on('exit',code=>{exitCode=code;fail(Error('native CLI exited before completed turn: '+code));});
   timeout=setTimeout(()=>fail(Error('native fixture timeout')),25000);
   rl.on('line',line=>{
     try{
       if(line.length>2_000_000)throw Error('fixture envelope too large');
       const x=JSON.parse(line), at=Math.round(performance.now());
       if(x.method){seen.set(x.method,(seen.get(x.method)||0)+1);cap.observe(x,at);}
       if(x.error){protocolError={id:x.id,code:x.error.code};throw Error('native protocol rejected message '+x.id+' ('+x.error.code+')');}
       if(x.id===0){write({method:'initialized',params:{}});request(1,'thread/start',{cwd,model:'tandem-fixture',modelProvider:'tandem-fixture',approvalPolicy:'never',sandbox:'read-only',ephemeral:true});}
       else if(x.id===1){threadId=x.result?.thread?.id;if(!threadId)throw Error('native thread start missing identity');request(2,'turn/start',{threadId,input:[{type:'text',text:'Isolated Tandem test fixture only.'}]});}
       if(x.method==='turn/completed'){if(x.params?.turn?.status!=='completed')throw Error('native turn did not complete');done();}
       if(x.method&&x.id!==undefined){write({id:x.id,error:{code:-32601,message:'This fixture never automatically approves server requests'}});}
     }catch(e){fail(e);}
   });
   request(0,'initialize',{clientInfo:{name:'tandem_loopback_fixture',title:'Tandem terminal pilot',version:'0.1.0'}});
   try{await end;}catch(e){console.error(JSON.stringify({scope:'failed native CLI fixture',version,protocolError,exitCode,events:Object.fromEntries(seen),provider:p.stats}));throw e;}
   const z=cap.summary();
   assert.equal(z.turnWindows.length,1);
   assert.equal(z.toolWindows.length,1);
   assert.equal(z.humanActionPoints.length,0);
   assert.equal(z.missingBoundaries,0);
   assert.equal(z.officialMinutesChanged,0);
   assert.equal(p.stats.matchingToolOutputs,1);
   assert.equal(p.stats.markerInOutput,true);
   const redacted=JSON.stringify(z);assert(!redacted.includes('tandem-answer'));assert(!redacted.includes(threadId));
   console.log(JSON.stringify({scope:'native Codex app-server; scripted loopback provider; no editor, no real model or real participant',version,
     counts:{turns:z.turnWindows.length,tools:z.toolWindows.length,approvalWindows:z.approvalWindows.length,humanPoints:z.humanActionPoints.length,officialMinutesChanged:0},
     timingBasis:z.clock,provider:p.stats},null,2));
 } finally {
   clearTimeout(timeout);
   if(child && child.exitCode===null){child.stdin.end();if(!child.killed)child.kill();}
   await p.close();
   rmSync(tmp,{recursive:true,force:true});
 }
}
run().catch(e=>{console.error(e.message);process.exitCode=1;});
