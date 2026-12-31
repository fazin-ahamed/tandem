// Synthetic host contract replay, actual adapter module. Run from patched Tandem tree.
// Usage: node research/integration-contracts.cjs /path/to/cases.jsonl [baseline-ref]
const fs=require("node:fs"), vm=require("node:vm"), path=require("node:path"), crypto=require("node:crypto"), cp=require("node:child_process"), assert=require("node:assert/strict");
const {EventEmitter}=require("node:events");
const out=process.argv[2], pin=process.argv[3]||"21c44bb6c37553e976c8c3c557a2297d2d74e8a4";
const files={cline:"cline.js",pi:"tandem.ts",amp:"amp.ts"};
const scripts={};for(const [tool,f] of Object.entries(files))for(const variant of ["base","new"]){
 const p="apps/adapters/"+f;
 let src=variant==="base"?cp.spawnSync("git",["show",pin+":"+p],{encoding:"utf8"}):{status:0,stdout:fs.readFileSync(p,"utf8")};
 if(src.status)continue;
 src=src.stdout.replace(/^import .*$/gm,"");src=tool==="cline"?src.replace("export default plugin;","globalThis.product=plugin;"):src.replace("export default function tandem","globalThis.product=function tandem");
 scripts[tool+variant]=new vm.Script(src,{filename:p});
}
const clone=x=>JSON.parse(JSON.stringify(x));
function host(tool,variant) {
 const events=[],handlers={},h={on:(k,cb)=>{handlers[k]=cb},system:{workspaceRoot:"/repo/a"}};
 const s=scripts[tool+variant];
 if(!s)return {events,handlers,h};
 function spawn(){const ch=new EventEmitter(); ch.unref=()=>{};ch.kill=()=>{};ch.stdin=new EventEmitter();ch.stdin.end=d=>{events.push(JSON.parse(d));queueMicrotask(()=>{ch.emit("exit",0);ch.emit("close",0)})};return ch}
 const c={crypto:crypto.webcrypto,randomUUID:crypto.randomUUID,createHash:crypto.createHash,isAbsolute:path.isAbsolute,fileURLToPath:require("node:url").fileURLToPath, __TANDEM_COMMAND__:["tandem"],spawn,setTimeout,clearTimeout,AbortSignal};
 s.runInNewContext(c);if(tool!=="cline")c.product(h);
 return {events,handlers,h,plugin:c.product};
}
const states=["completed","failed","aborted","needs_approval",null],tools=[["read_file","read"],["terminal","shell"],["editor","edit"],["other-plugin","other"]],forms=["root","child","unknownProject","noAgent","foreignParentType"];
async function cline(v,a){
 const {events,plugin}=host("cline",v), {seq,status,tool,form}=a;
 const root=form==="unknownProject"?"relative":"\/repo\/cline",id={conversationId:"conversation",runId:"fixture-run",agentId: form==="noAgent"?null:"actor",parentAgentId:form==="child"?"chief":form==="foreignParentType"?7:null};
 const valid=["root","child"].includes(form), ord=[], outcomes=[];
 const alt={...id,runId:"overlapping-other-host-run"};const next={...id,runId:"next-host-run"};
 if(plugin){
 plugin.setup({}, {cwd:root});}
 const start=async (s)=>{await plugin?.hooks.beforeRun({snapshot:s})},stop=async(s,x)=>{await plugin?.hooks.afterRun({snapshot:s,result:{status:x,messages:[{content:"DO_NOT_RETAIN"}]}})};
 const tc=(s,flag,tid)=>plugin?.hooks.afterTool({snapshot:s,tool:{name:tool[0]},toolCall:{toolCallId:tid},input:{path:"DO_NOT_RETAIN"},result:{isError:flag,output:"DO_NOT_RETAIN"}});
 const f=status==="failed"?true:status==="completed"?false:undefined;
 const toolState=f===true?"failed":f===false?"completed":"unknown",endState=states.slice(0,3).includes(status)?({completed:"completed",failed:"failed",aborted:"interrupted"})[status]:"unknown";
 const stat=()=>({category:tool[1],result:toolState,count:1});
 if(seq===0||seq===1||seq===3||seq===5){
 if(seq===3)await stop(id,status);
 if(seq===5)tc(id,f,"orphan");await start(id);if(seq===3)await stop({...id,runId:"old-generation"},status);if(seq===5)await start(id);tc(id,f,"one");if(seq===1)tc(id,f,"one");await stop(id,status);if(seq===5){await stop(id,status);await start(id);await stop(id,status);}
 ord.push("start","stop");outcomes.push([endState,[stat()]]);
 }else if(seq===2){
 await start(id);await start(alt);tc(alt,f,"one");tc(id,f,"one");await stop(alt,status);await stop(id,null);ord.push("start","start","stop","stop");outcomes.push([endState,[stat()]],["unknown",[stat()]]);
 }else{await start(id);tc(id,f,"one");await stop(id,status);await start(next);await stop(next,null);ord.push("start","stop","start","stop");outcomes.push([endState,[stat()]],["unknown",[]]);}
 const actual=events.map(e=>e.event);assert.deepEqual(actual,valid?ord:[]);
 if(valid){assert.deepEqual(events.filter(e=>e.event==="stop").map(e=>[e.tandem_summary.outcome,e.tandem_summary.tools]),outcomes);for(const ev of events)assert.equal(ev.cwd,root);assert.equal(new Set(events.map(e=>e.tandem_receipt)).size,events.length);assert.equal(new Set(events.map(e=>e.tandem_turn)).size,events.length/2);assert.equal(new Set(events.map(e=>e.session_id)).size,(seq===2||seq===4)?2:1);for(const start of events.filter(e=>e.event==="start")){assert(events.some(e=>e.event==="stop"&&e.session_id===start.session_id&&e.tandem_turn===start.tandem_turn));assert(start.session_id.startsWith(form==="child"?"child:":"root:"))}assert(!JSON.stringify(events).includes("DO_NOT_RETAIN"));}
 return {positive:valid,receipts:events.length,outcomes:events.filter(e=>e.event==="stop").map(e=>e.tandem_summary?.outcome)};
}
const pairs=["sharedAcrossRepos","rootAndChild","prefixCollision","distinctThreads","sameOwner"],modes=["interactive","print","rpc","sub","script"];
async function pi(v,a){
 const {events,handlers}=host("pi",v),{pair,seq,mode,failed}=a;
 const ctx=(id,cwd,child=false)=>({cwd,agent:{kind:child||mode==="sub"?"sub":"root"},sessionManager:{getSessionId:()=>id},hasUI:mode!=="print",mode:mode==="print"?"print":mode==="rpc"?"rpc":"tui"});
 const x=ctx(pair==="prefixCollision"?"child:s":"s","/project/a"),y=ctx(pair==="distinctThreads"?"t":"s",pair==="sharedAcrossRepos"?"/project/other":"/project/a",pair==="rootAndChild"||pair==="prefixCollision");
 const who=c=>[c.cwd,c.agent.kind,c.sessionManager.getSessionId()].join(" ");
 const op=seq===0?["SA","TA","EA","SB","TB","EB"]:seq===1?["SA","SB","TA","TB","EA","EB"]:seq===2?["SB","SA","TA","TB","EB","EA"]:seq===3?["SA","SB","SA","TA","TA","TB","EB","EA","EB"]:["EA","TB","SA","SB","TA","TB","EA","EB","TA","EA"];
 const live=new Map(),expected=[];
 for(const c of [x,y]){await handlers.input({source:mode==="script"?"extension":"interactive",text:"DO_NOT_RETAIN"},c);if(mode==="interactive"&&c.agent.kind!=="sub")expected.push({event:"prompt",who:who(c),cwd:c.cwd});}
 for(const op1 of op){
 const c=op1[1]==="A"?x:y,key=who(c);
 if(op1[0]==="S"){await handlers.agent_start({},c);if(!live.has(key)){live.set(key,new Set());expected.push({event:"start",who:key,cwd:c.cwd})}}
 if(op1[0]==="T"){await handlers.tool_execution_end({toolCallId:op1[1],toolName:"read",isError:failed,result:"DO_NOT_RETAIN"},c);live.get(key)?.add(op1[1]);}
 if(op1[0]==="E"){await handlers.agent_end({},c);if(live.has(key)){const count=live.get(key).size;live.delete(key);expected.push({event:"stop",who:key,cwd:c.cwd,count})}}
 }
 assert.equal(events.length,expected.length);const keys=new Map(), inverse=new Map(),turns=new Map();
 expected.forEach((e,i)=>{const q=events[i];assert.equal(q.event,e.event);assert.equal(q.cwd,e.cwd);if(keys.has(e.who))assert.equal(q.session_id,keys.get(e.who));else keys.set(e.who,q.session_id);if(inverse.has(q.session_id))assert.equal(e.who,inverse.get(q.session_id));else inverse.set(q.session_id,e.who);
 if(e.event==="start")turns.set(e.who,q.tandem_turn);if(e.event==="stop"){assert.equal(q.tandem_turn,turns.get(e.who));assert.equal(q.tandem_summary?.tools?.reduce((n,x)=>n+x.count,0)??0,e.count);}
 });
 assert(!JSON.stringify(events).includes("DO_NOT_RETAIN"));return {positive:true,receipts:events.length,uniqueSessions:keys.size};
}
const paths=[["/repo/literal%2F","/repo/literal%2F"],["/repo/100%done","/repo/100%done"],["file:///repo/with%20space","/repo/with space"],["/repo/#group","/repo/#group"],["file:///repo/escaped%2520name","/repo/escaped%20name"],["relative/path",null]];
async function amp(v,a){const {events,handlers,h}=host("amp",v);const {url,seq,parent}=a;h.system.workspaceRoot=url[0];const id={thread:{id:"thread"}},c={thread:parent===2?{}:{parentThreadID:parent===3?()=>{throw Error("missing")}:parent===4?async()=>"unknown":async()=>parent===1?"parent":null}};
 let s,e;
 if(seq===0){await handlers["agent.start"](id,c);await handlers["agent.end"](id)}
 if(seq===1){await handlers["agent.start"](id,c);h.system.workspaceRoot="/repo/switch";await handlers["agent.end"](id)}
 if(seq===2){s=handlers["agent.start"](id,c);h.system.workspaceRoot="/repo/new-before-parent";e=handlers["agent.end"](id);await Promise.all([s,e])}
 if(seq===3){await handlers["agent.end"](id);await handlers["agent.start"](id,c);await handlers["agent.start"](id,c);await handlers["agent.end"](id);await handlers["agent.end"](id)}
 if(seq===4){await handlers["agent.start"](id,c);await handlers["agent.end"](id);await handlers["agent.start"](id,c);await handlers["agent.end"](id)}
 const ok=parent===0&&url[1]!==null,expected=ok?(seq===4?["start","stop","start","stop"]:["start","stop"]):[];assert.deepEqual(events.map(e=>e.event),expected);for(const e of events)assert.equal(e.cwd,url[1]);for(let i=0;i<events.length;i+=2)assert.equal(events[i].tandem_turn,events[i+1].tandem_turn);return {positive:ok,receipts:events.length};}
const cases=[];
for(const form of forms)for(const tool of tools)for(const status of states)for(let seq=0;seq<6;seq++)cases.push(["cline",cline,{form,tool,status,seq}]);
for(const pair of pairs)for(const mode of modes)for(let seq=0;seq<5;seq++)for(const failed of [false,true])cases.push(["pi",pi,{pair,mode,seq,failed}]);
for(const url of paths)for(let parent=0;parent<5;parent++)for(let seq=0;seq<5;seq++)cases.push(["amp",amp,{url,parent,seq}]);
(async()=>{const rows=[];let id=2010;for(const [family,fn,params] of cases){const r={id:++id,track:"integrations",family,input:params,evidence:"synthetic host API + actual adapter JS, simulated process acknowledgement",checks:{}};for(const v of ["base","new"]){try{r.checks[v]={pass:true,result:await fn(v,params)}}catch(e){r.checks[v]={pass:false,error:String(e.message).slice(0,220)}}}
r.pass=r.checks.new.pass;r.outcome=r.pass?"pass":"fail";rows.push(r);}
assert.equal(rows.length,1000);fs.writeFileSync(out,rows.map(r=>JSON.stringify(r)).join("\n")+"\n");for(const fam of Object.keys(files)){const l=rows.filter(r=>r.family===fam);console.log(fam,l.length,l.filter(r=>r.checks.base.pass).length,l.filter(r=>r.pass).length);if(l.some(r=>!r.pass))console.log(l.find(r=>!r.pass));}if(rows.some(r=>!r.pass))process.exitCode=1;})();
