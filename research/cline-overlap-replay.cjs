// Real sqlite/recorder with controlled Cline callbacks (not a native Cline process).
const fs=require("node:fs"), os=require("node:os"), path=require("node:path"), cp=require("node:child_process"), {pathToFileURL}=require("node:url"), {DatabaseSync}=require("node:sqlite"),assert=require("node:assert/strict");
const [exe,out]=process.argv.slice(2).map(x=>path.resolve(x)),base=fs.mkdtempSync(path.join(os.tmpdir(),"tandem-overlap-"));
(async()=>{try {process.env.HOME=base;process.env.TANDEM_STATE=path.join(base,"state");const p=path.join(base,"repo");fs.mkdirSync(p);cp.execFileSync("git",["init","-q"],{cwd:p});cp.execFileSync(exe,["add",p],{cwd:p});cp.execFileSync(exe,["recovery","--enable","--machine"]);
const file=path.join(base,"tandem.mjs");fs.writeFileSync(file,fs.readFileSync("apps/adapters/cline.js","utf8").replace("__TANDEM_COMMAND__",JSON.stringify([exe,"hook","cline","--managed"])));
const probe=async v=>{const z=(await import(pathToFileURL(file).href+"?worker="+v)).default;z.setup({},{cwd:p});return z.hooks;};
const a={conversationId:"c",agentId:"a",parentAgentId:null,runId:"a"},b={...a,runId:"b"};
const [h,r]=await Promise.all([probe(1),probe(2)]);const begin=(v,s)=>v.beforeRun({snapshot:s}),end=(v,s)=>v.afterRun({snapshot:s,result:{status:"completed"}});
const db=new DatabaseSync(path.join(process.env.TANDEM_STATE,"recorder.sqlite3"),{readOnly:true});
const stats=()=>({events:db.prepare("select event_type,count(*) n from events where source='cline' group by 1 order by 1").all(),turns:db.prepare("select disposition,count(*) n from machine_turns where source='cline' group by 1 order by 1").all()});
await Promise.all([begin(h,a),begin(h,b)]);await end(h,b);await end(h,a);const original=stats();assert.equal(original.events.reduce((t,x)=>t+x.n,0),4);assert.deepEqual(original.events.map(x=>[x.event_type,x.n]),[["agent.run.end",2],["agent.run.start",2]]);
await begin(h,a);await end(h,a);const same=stats();assert.deepEqual(original,same);
await new Promise(ok=>setTimeout(ok,25));await begin(r,a);await end(r,a);const restarted=stats();assert.deepEqual(restarted.events.map(x=>[x.event_type,x.n]),original.events.map(x=>[x.event_type,x.n]));assert(restarted.turns.some(x=>x.disposition==="conflict"&&x.n===1));
const result={evidence:"actual native recorder/SQLite; synthetic host callbacks",afterTwoConcurrentRuns:original,identicalSameWorkerReplay:same,afterRestartWithNoOriginalTimestamps:restarted,note:"Cross-worker repeat does not add another official event; ambiguity disputes the old machine receipt instead. Native Cline provider session coverage is separate."};db.close();fs.writeFileSync(out,JSON.stringify(result,null,2));console.log("2 overlapping, 2 completed; replay added 0; cross-worker mismatch quarantined");
}finally{fs.rmSync(base,{recursive:true,force:true});}})().catch(e=>{console.error(e);process.exitCode=1});
