// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// Cline 3 JS plugin. No prompt, argument, result text, file bytes or token text is read.
// Only boundaries the host supplies are reported. Returning undefined never changes the host run.
import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";

const COMMAND = __TANDEM_COMMAND__;
let root;
const runs = new Map();
const settled = new Set();
const pendingStops = new Map();
// Bounded recent suppression; after a worker restart or eviction the durable
// recorder sees the same generation, never a fresh independent task. If clocks
// disagree on replay, the receipt is disputed rather than silently doubled.
function generation(key) {
  const b=createHash("sha256").update("tandem:cline:host-run:v1:"+key).digest();
  b[6]=(b[6]&15)|128;b[8]=(b[8]&63)|128;
  const h=b.subarray(0,16).toString("hex");
  return h.slice(0,8)+"-"+h.slice(8,12)+"-"+h.slice(12,16)+"-"+h.slice(16,20)+"-"+h.slice(20);
}
const textId = s => typeof s === "string" && s.length > 0 && s.length <= 512;
function key(snapshot) {
  if (!root || !textId(snapshot?.conversationId) || !textId(snapshot?.agentId) || !textId(snapshot?.runId)) return;
  const parent = snapshot.parentAgentId;
  if (parent != null && !textId(parent)) return;
  // Separate conversation, worker, generation and checkout; never send host conversation/agent IDs.
  return (parent != null ? "child:" : "root:") + createHash("sha256").update(JSON.stringify([root,snapshot.conversationId,snapshot.agentId,parent ?? null,snapshot.runId])).digest("hex");
}
function wire(payload) {
  return JSON.stringify({...payload,tandem_at_ms:Date.now(),tandem_receipt:randomUUID()});
}
function report(body) {
  return new Promise(done => {
    let settled=false, child;
    const finish=ok=>{if (!settled) {settled=true;clearTimeout(timer);done(ok)}};
    const timer=setTimeout(()=>{try {child?.kill()} catch {} finish(false)},900);
    const attempt=retry=>{
      try {
        child=spawn(COMMAND[0],COMMAND.slice(1),{stdio:["pipe","ignore","ignore"],windowsHide:true});
        child.once("error",()=>finish(false));
        child.once("close",code=>{
          if (settled) return;
          // Only retry the identical receipt after an explicitly retryable failure.
          if (code===1 && retry) attempt(false); else finish(code===0 || code===2);
        });
        child.stdin.on("error",()=>{});child.stdin.end(body);
      } catch {finish(false)}
    };
    attempt(true);
  });
}
async function sendStop(session, row) {
  if (!row) return;
  if (row.flight) {await row.flight; return;}
  // Keep only bounded in-memory receipts for a short legitimate replay, not indefinitely.
  if (Date.now()>row.deadline || row.attempts>=2) {pendingStops.delete(session); return;}
  row.attempts++;
  row.flight = (async()=>{
    if (!await row.start || Date.now()>row.deadline) {pendingStops.delete(session); return;}
    // The additional host-delivered callback reuses the *original* stop bytes, not a new time or receipt.
    if (await report(row.body) || row.attempts>=2) pendingStops.delete(session);
  })();
  try {await row.flight;} finally {row.flight=null;}
}
const plugin = {
  name:"tandem", manifest:{capabilities:["hooks"]},
  setup(_api,ctx) {
    const a=ctx?.cwd, b=ctx?.workspaceInfo?.rootPath;
    const chosen=a ?? b;
    root=typeof chosen==="string" && isAbsolute(chosen) && !chosen.includes("\0") ? chosen : undefined;
  },
  hooks:{
    async beforeRun({snapshot}={}) {
      const session=key(snapshot);
      if (!session || settled.has(session) || runs.has(session) || runs.size>=128) return;
      const run={host:snapshot.runId,cwd:root,turn:generation(session), ids:new Set(), counts:new Map()};
      runs.set(session,run);
      run.start=report(wire({event:"start",cwd:run.cwd,session_id:session,tandem_turn:run.turn}));
      const ok=await run.start;
      if (!ok && runs.get(session)===run) runs.delete(session);
    },
    afterTool({snapshot,tool,toolCall,result}={}) {
      const run=runs.get(key(snapshot));
      const id=toolCall?.toolCallId;
      if (!run || run.host!==snapshot?.runId || !textId(id) || run.ids.has(id) || run.ids.size>=1024) return;
      run.ids.add(id);
      const name=tool?.name ?? toolCall?.toolName;
      const category=["file_read","read_file","read_files","read"].includes(name)?"read":
        ["editor","write_file","apply_patch"].includes(name)?"edit":["shell","terminal","bash","execute_command","run_commands"].includes(name)?"shell":"other";
      // An absent error flag isn't proof of success. Do not inspect the result body.
      const rows=Array.isArray(result?.output) && result.output.length>0 && result.output.length<=128 ? result.output : null;
      const outcome=result?.isError===true?"failed":rows?
        (rows.every(v=>v?.success===true)?"completed":rows.every(v=>v?.success===false)?"failed":"unknown"):
        result?.isError===false?"completed":"unknown";
      const k=category+":"+outcome;
      const item=run.counts.get(k)??{category,result:outcome,count:0};item.count++;run.counts.set(k,item);
    },
    async afterRun({snapshot,result}={}) {
      const session=key(snapshot), run=runs.get(session);
      if (!run) {await sendStop(session,pendingStops.get(session)); return;}
      if (run.host!==snapshot?.runId) return;
      runs.delete(session);
      settled.add(session);
      if (settled.size>2048) {const expired=settled.values().next().value; settled.delete(expired); pendingStops.delete(expired);}
      const outcome=({completed:"completed",failed:"failed",aborted:"interrupted"})[result?.status];
      const body=wire({event:"stop",cwd:run.cwd,session_id:session,tandem_turn:run.turn,
        tandem_summary:{version:1,outcome:typeof outcome==="string"?outcome:"unknown",tools:[...run.counts.values()]}});
      const row={body,start:run.start,deadline:Date.now()+14000,attempts:0,flight:null};
      pendingStops.set(session,row); await sendStop(session,row);
    }
  }
};
export default plugin;
