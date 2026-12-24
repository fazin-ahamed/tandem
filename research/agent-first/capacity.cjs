'use strict';
const http=require('node:http'), {fork}=require('node:child_process');
const {performance,monitorEventLoopDelay}=require('node:perf_hooks');
const {project}=require('./lifecycle.cjs');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const P=(a,p)=>{let b=[...a].sort((x,y)=>x-y);return b[Math.max(0,Math.ceil(b.length*p)-1)];};
const N=10000;
async function worker(){
 const agent=new http.Agent({keepAlive:true,maxSockets:N}); let socket=new Map(), seen=0, failure=0;
 async function open(i,port){return new Promise(ok=>{
    const req=http.get({port,host:'127.0.0.1',path:'/sse/'+i,agent},res=>{
      socket.set(i,req); res.setEncoding('utf8'); res.on('data',s=>{seen+=(s.match(/event: update/g)||[]).length;});ok();
    });
    req.on('error',()=>{failure++;ok();});
 });}
 process.on('message',async ({mode,port})=>{
    if(mode==='open'){for(let i=0;i<N;i+=200)await Promise.all(Array.from({length:200},(_,j)=>open(i+j,port)));process.send({mode,open:socket.size,failure});}
    if(mode==='reconnect'){for(let i=0;i<1000;i++){socket.get(i).destroy();socket.delete(i);}for(let i=0;i<1000;i+=100)await Promise.all(Array.from({length:100},(_,j)=>open(i+j,port)));process.send({mode,open:socket.size,failure});}
    if(mode==='sample')process.send({mode,open:socket.size,seen,failure});
    if(mode==='close'){for(const r of socket.values())r.destroy();agent.destroy();process.exit(0);}
 });
}
async function main(){
 const states=new Map(), active=new Map(); let peak=0, received=0, emitted=0, dropped=0;
 const loop=monitorEventLoopDelay({resolution:20});loop.enable();
 const server=http.createServer((req,res)=>{
   if(req.method==='GET'&&req.url.startsWith('/sse/')){
     const i=Number(req.url.slice(5)); const old=active.get(i);if(old)old.destroy();
     active.set(i,res);peak=Math.max(peak,active.size);
     res.setHeader('content-type','text/event-stream');res.write('event: ready\ndata: 1\n\n');
     req.on('close',()=>{if(active.get(i)===res)active.delete(i);});return;
   }
   if(req.method==='POST'&&req.url==='/batch'){
     let body=''; req.on('data',b=>body+=b);req.on('end',()=>{
       const pairs=JSON.parse(body);
       for(const [i,t] of pairs){
         received++;
         const rows=states.get(i)||[];
         const b={source:'codex',activation:'r',kind:'tool',epoch:'e',operation:'o'+t,session:'s'};
         const old=rows.length>=24?rows.slice(-22):rows;
         const next=[...old,{...b,id:'i'+t,t,phase:'start'},{...b,id:'i'+t,t:t+1,phase:'end'}];
         states.set(i,next);
         const z=project(next);
         const stream=active.get(i);
         if(stream&&!stream.destroyed&&stream.writableLength<=4096){stream.write('event: update\ndata: '+z.localClockUnion[0].ms+'\n\n');emitted++;}
         else dropped++;
       }
       res.end('ok');
     });return;
   }
   res.writeHead(404).end();
 });
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const port=server.address().port;
 const child=fork(__filename,['worker'],{stdio:['ignore','inherit','inherit','ipc']});
 const ask=mode=>new Promise((r,j)=>{let me=x=>{if(x.mode===mode)r(x);else j(Error('mismatched reply'));};child.once('message',me);child.send({mode,port});});
 const ingestAgent=new http.Agent({keepAlive:true,maxSockets:16});
 const sample=async(rate,ticks,offset)=>{
   const start=performance.now(), times=[], pending=[];
   for(let k=0;k<ticks;k++){
     await sleep(Math.max(0,start+100*k-performance.now()));
     const due=start+100*k;
     const pairs=Array.from({length:rate/10},(_,j)=>{const n=offset+k*(rate/10)+j;return[n%N,n*3];});
     pending.push(new Promise((yes,no)=>{
       const req=http.request({host:'127.0.0.1',port,path:'/batch',agent:ingestAgent,method:'POST',headers:{'content-type':'application/json'}},res=>{
         res.resume();res.on('end',()=>{times.push(performance.now()-due);if(res.statusCode!==200)no(Error('HTTP '+res.statusCode));else yes();});
       });req.on('error',no);req.end(JSON.stringify(pairs));
     }));
   }
   await Promise.all(pending);
   return {targetPairsPerSecond:rate,ticks,acks:times.length,p50ms:P(times,.5),p95ms:P(times,.95),p99ms:P(times,.99),pacingSeconds:ticks/10,elapsedMs:performance.now()-start};
 };
 try{
   const a=await ask('open'); if(a.open!==N||a.failure)throw Error(JSON.stringify(a));
   const baselineMemory=process.memoryUsage().rss;
   const steady=await sample(500,100,0);
   const reconnect=ask('reconnect');
   const burst=await sample(2000,50,5000);
   const b=await reconnect;
   await sleep(200);
   const stats=await ask('sample');
   const result={scope:'loopback in-memory shadow evidence; NO real Tandem server, DB, auth, TLS, proxy or WAN',node:process.version,
    simultaneousPeak:peak,activeAtEnd:active.size,receivedPairs:received,emittedUpdates:emitted,droppedOrOffline:dropped,client:stats,reconnect:b,
    steady,burst,serverRssMiB:Math.round(process.memoryUsage().rss/1048576),serverPreLoadRssMiB:Math.round(baselineMemory/1048576),loopP99ms:loop.percentile(99)/1e6};
   console.log(JSON.stringify(result,null,2));
   if(peak!==N||b.open!==N||b.failure||active.size!==N||received!==15000||emitted+dropped!==received||stats.seen!==emitted)process.exitCode=1;
 }finally{
   child.send({mode:'close'});ingestAgent.destroy();
   for(const res of active.values())res.destroy(); server.close();loop.disable();
 }
}
if(process.argv[2]==='worker')worker();else main().catch(e=>{console.error(e);process.exit(1);});
