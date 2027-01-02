// SPDX-License-Identifier: AGPL-3.0-only
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");

// Execute the installed plugin source. Only the child process and the host API are fake.
function host(file, exit = 0, argv = []) {
  const sent = [], handlers = {};
  const source = readFileSync(require.resolve("./" + file), "utf8")
    .replace(/export const name = .*$/m, "").replace("export function apply", "plugin = function apply")
    .replace(/^import .*$/gm, "").replace(/export (default|const TandemPlugin =)/, "plugin =");
  const plugin = runInNewContext(source, {
    process: { argv }, crypto:require("node:crypto").webcrypto,
    __TANDEM_COMMAND__: ["tandem"], setTimeout, clearTimeout, AbortSignal, AbortController, createHash:require("node:crypto").createHash,
    fileURLToPath:require("node:url").fileURLToPath, isAbsolute:require("node:path").isAbsolute,
    spawn: () => ({
      on(event, f) { if (event === "exit" || event === "close") Promise.resolve().then(() => f(Array.isArray(exit) ? exit.shift() : exit)); }, unref() {},
      stdin: { on() {}, end(value, done) { sent.push(JSON.parse(value)); done?.(); } },
    }),
  });
  return { sent, handlers, plugin, on: (key, cb) => { handlers[key] = cb; }, system: { workspaceRoot: "/p" } };
}

test("headless, RPC and extension input never become human prompts, runs survive", async () => {
  const h = host("tandem.ts");
  h.plugin(h);
  const ctx = { sessionManager: { getSessionId: () => "one" }, hasUI: true, cwd: "/p" };
  for (const flags of [{ hasUI: false }, { mode: "print" }, { mode: "rpc" }, { mode: "json" }, { agent: { kind: "sub" } }]) {
    await h.handlers.input({ source: "interactive" }, { ...ctx, ...flags });
    await h.handlers.before_agent_start?.({}, { ...ctx, ...flags });
  }
  for (const source of ["rpc", "script", "extension", undefined]) await h.handlers.input({ source }, ctx);
  for (const event of ["agent_start", "agent_start", "agent_end", "session_shutdown"]) {
    await h.handlers[event]({}, { ...ctx, mode: "print" });
  }
  await h.handlers.input({ source: "interactive", text: "secret" }, { ...ctx, mode: "tui" });
  assert.deepEqual(h.sent.map(({tandem_receipt,tandem_at_ms,tandem_turn,...payload})=>payload), ["start", "stop", "prompt"].map(event => ({ event, session_id: "root:"+require("node:crypto").createHash("sha256").update(JSON.stringify(["/p","one"])).digest("hex"), cwd: "/p", ...(event === "prompt" ? {word_count:1} : {}) })));
});

test("OpenCode retries uncertain parents and suppresses child and synthetic inputs", async () => {
  const h = host("opencode.js");
  const replies = [null, {}, { data: { id: "other" } }, { error: true, data: { id: "one" } }, { data: { id: "one" } }];
  const plugin = await h.plugin({ directory: "/p", client: { session: { get: async ({path}) => {
    if(path.id === "child") return { data: { id: "child", parentID: "one" } };
    const next = replies.shift();
    if (!next) throw Error();
    return next;
  } } } });
  const prompt = (sessionID, parts = [{ type: "text", text: "secret" }]) => plugin["chat.message"]({ sessionID }, { parts });
  for (const id of ["one", "one", "one", "one", "child", "child", "one"]) await prompt(id);
  await prompt("one", []);
  await prompt("one", [{ type: "text", synthetic: true }, { type: "file" }]);
  for (const type of ["busy", "busy", "idle", "idle"]) {
    await plugin.event({ event: { type: "session.status", properties: { sessionID: "one", status: { type } } } });
  }
  await new Promise(setImmediate);
  assert.deepEqual(h.sent.map(({tandem_receipt,tandem_at_ms,tandem_turn,...payload})=>payload), ["prompt", "start", "stop"].map(event => ({ event, session_id: "one", cwd: "/p", ...(event === "prompt" ? {word_count:1} : {}) })));
});

test("OpenCode run keeps agent activity without asserting a human prompt", async () => {
  for (const args of [["run"], ["--log-level", "DEBUG", "run"]]) {
    const h = host("opencode.js", 0, ["node", "opencode", ...args]);
    const sessionID = "one";
    const client = { session: { get: async () => ({ data: { id: sessionID } }) } };
    const plugin = await h.plugin({ directory: "/p", client });
    await plugin["chat.message"]({ sessionID }, { parts: [{ type: "text", text: "automatic" }] });
    for (const type of ["busy", "idle"]) {
      await plugin.event({ event: { type: "session.status", properties: { sessionID, status: { type } } } });
    }
    await new Promise(setImmediate);
    assert.deepEqual(h.sent.map(row => row.event), ["start", "stop"]);
  }
});

test("Amp starts are never prompts and unknown parentage fails closed", async () => {
  const h = host("amp.ts");
  h.plugin(h);
  const e = { thread: { id: "one" } };
  for (const parentThreadID of [undefined, () => undefined, () => { throw Error(); }, () => "parent", () => null]) {
    await h.handlers["agent.start"](e, { thread: { parentThreadID } });
    await h.handlers["agent.end"](e);
  }
  assert.deepEqual(h.sent.map(x => x.event), ["start", "stop"]);
});

test("Amp end racing parent lookup follows the accepted start exactly once", async () => {
  const h = host("amp.ts");
  h.plugin(h);
  const e = { thread: {id: "race"} };
  let resolve;
  const slow = new Promise(r => { resolve = r; });
  const start=h.handlers["agent.start"](e,{thread:{parentThreadID:()=>slow}});
  const stop=h.handlers["agent.end"](e);
  resolve(null);
  await Promise.all([start,stop]);
  assert.deepEqual(h.sent.map(x=>x.event),["start","stop"]);
});

test("Amp never closes a rejected start", async () => {
  const h = host("amp.ts", 1);
  h.plugin(h);
  const e = {thread:{id:"failed"}};
  await h.handlers["agent.start"](e,{thread:{parentThreadID:()=>null}});
  await h.handlers["agent.end"](e);
  assert.deepEqual(h.sent.map(x=>x.event),["start"]);
});

test("a delayed OpenCode session cannot block another run or retime its endpoints", async () => {
  const h=host("opencode.js");
  let release;
  const p=await h.plugin({directory:"/p",client:{session:{get:()=>new Promise(r=>{release=r;})}}});
  await p["chat.message"]({sessionID:"slow"},{parts:[{type:"text",text:"secret"}]});
  for(const type of ["busy","idle"]) await p.event({event:{type:"session.status",properties:{sessionID:"fast",status:{type}}}});
  await new Promise(setImmediate);
  assert.deepEqual(h.sent.map(x=>x.event),["start","stop"]);
  assert.equal(h.sent[0].tandem_turn,h.sent[1].tandem_turn);
  release({data:{id:"slow"}});
  await new Promise(setImmediate);
  assert.ok(h.sent[2].tandem_at_ms <= h.sent[0].tandem_at_ms);
  assert.equal(JSON.stringify(h.sent).includes("secret"),false);
});
test("Pi child emits lifecycle only", async () => {
  const h=host("tandem.ts");h.plugin(h);
  const ctx={agent:{kind:"sub"},cwd:"/p",hasUI:true,sessionManager:{getSessionId:()=>"s"}};
  for(const k of ["input","agent_start","agent_end"]) await h.handlers[k]({source:"interactive"},ctx);
  assert.deepEqual(h.sent.map(x=>x.event),["start","stop"]);
  assert.notEqual(h.sent[0].tandem_receipt,h.sent[1].tandem_receipt);
  assert.equal(h.sent[0].tandem_turn,h.sent[1].tandem_turn);
});

test("a top-level Pi session cannot impersonate a child with a colliding id", async () => {
  const h=host("tandem.ts");h.plugin(h);
  const contexts=["child:s","s"].map((id,i)=>({cwd:"/p",sessionManager:{getSessionId:()=>id},agent:{kind:i?"sub":"root"}}));
  for (const k of ["agent_start","agent_end"]) for (const ctx of contexts) await h.handlers[k]({},ctx);
  assert.deepEqual(h.sent.map(e=>e.event),["start","start","stop","stop"]);
  assert.notEqual(h.sent[0].session_id,h.sent[1].session_id);
  assert.equal(h.sent[0].tandem_turn,h.sent[2].tandem_turn);
  assert.equal(h.sent[1].tandem_turn,h.sent[3].tandem_turn);
});

test("Pi diagnostics collapse repeated tool ends and retry the exact receipt once", async () => {
  const h = host("tandem.ts", [1, 0, 0]);
  h.plugin(h);
  const ctx = { cwd: "/p", sessionManager: { getSessionId: () => "id" } };
  await h.handlers.agent_start({}, ctx);
  for (let i=0; i<2; i++) await h.handlers.tool_execution_end({
    toolCallId: "private-id", toolName: "bash", isError: true, result: "private-output",
  }, ctx);
  await h.handlers.message_end({message:{role:"assistant",content:"private-response",usage:{input:2,output:3}}}, ctx);
  await h.handlers.agent_settled({aborted:true}, ctx);
  await h.handlers.agent_end({}, ctx);
  assert.deepEqual(h.sent.map(x=>x.event), ["start","start","stop"]);
  assert.deepEqual(h.sent[1],h.sent[0]);
  assert.deepEqual(h.sent[2].tandem_summary, {version:1, outcome:"interrupted",input_tokens:2,output_tokens:3,
    tools:[{category:"shell",result:"failed",count:1}]});
  assert.doesNotMatch(JSON.stringify(h.sent), /private/);
});

const location = { directory: "/p", workspaceID: "w" };
function event(type, seq, data = {}, version = 1) {
  return { type: "session."+type, id: "evt_"+seq, created: 1000+seq, data:{sessionID:"s", ...data},
    durable:{aggregateID:"s",seq,version} };
}
async function openCodeTwo(events, lookup = () => ({id:"s",location}), codes = 0) {
  const h = host("opencode-v2.js", codes);
  const close = await h.plugin.setup({ location, session: {get:lookup},
    event: {async *subscribe() {yield* events;}} });
  await close();
  return h.sent;
}
test("OpenCode v2 uses ordered execution receipts without inferring who sent an inbox item", async () => {
  const tool = event("tool.failed", 4, {id:"private",executed:true,output:"private"}, 2);
  const sent = await openCodeTwo([
    event("inbox.created",1,{text:"private"}), event("execution.started",2),event("execution.started",2),
    event("tool.input.started",3,{id:"private",name:"read"}),tool,tool,
    event("step.ended",5,{tokens:{input:42,output:17}}),
    event("execution.failed",6),event("execution.failed",6),
  ], undefined, [1,0,0]);
  assert.deepEqual(sent.map(x=>x.event), ["start","start","stop"]);
  assert.deepEqual(sent[0],sent[1]);
  assert.equal(sent[1].tandem_turn,sent[2].tandem_turn);
  assert.equal(sent[2].tandem_at_ms,1006);
  assert.deepEqual(sent[2].tandem_summary,{version:1,outcome:"failed",input_tokens:42,output_tokens:17,
    tools:[{category:"read",result:"failed",count:1}]});
  assert.doesNotMatch(JSON.stringify(sent), /private/);
});

test("OpenCode v2 never borrows a project, parent or generation from another execution", async () => {
  const start=event("execution.started",1), stop=event("execution.succeeded",2);
  const other={...location,workspaceID:"other"};
  for (const bad of [null,{id:"other",location},{id:"s",location:other},{id:"s",location:{}}]) {
    assert.deepEqual(await openCodeTwo([start,stop],()=>bad),[]);
  }
  for (const bad of [{id:"s", location:other}, {id:"s",location,parentID:"switched"}]) {
    const choices=[{id:"s",location},bad];
    assert.deepEqual((await openCodeTwo([start,stop],()=>choices.shift())).map(x=>x.event),["start"]);
  }
  assert.deepEqual(await openCodeTwo([{...start,location:other},stop]),[]);
  assert.deepEqual(await openCodeTwo([{...start,id:""},stop]),[]);
  assert.deepEqual(await openCodeTwo([start,stop],()=>{throw Error("registry offline");}),[]);
  assert.deepEqual((await openCodeTwo([start,{...stop,created:777}])).map(x=>x.event),["start"]);
  assert.deepEqual((await openCodeTwo([start,event("execution.started",4),stop,event("execution.succeeded",5)]))
    .map(x=>x.tandem_at_ms), [1001,1004,1005]);
});

test("Amp URI, turn identity, deduplicated tool results and no message content", async () => {
  const h = host("amp.ts");
  h.system.workspaceRoot = { toString: () => "file:///work/two%20words" };
  h.plugin(h);
  const thread = { id: "thread" };
  const start = { thread, id: "turn", message: "secret" };
  await h.handlers["agent.start"](start, { thread: { parentThreadID: () => null } });
  await h.handlers["agent.end"]({thread, id: "old"});
  for (let i = 0; i < 2; i++) h.handlers["tool.result"]({
    thread, tool: "shell_command", toolUseID: "secret", status: "error", output: "secret",
  });
  await h.handlers["agent.end"]({...start, status: "error"});
  assert.equal(h.sent.length, 2);
  assert.equal(h.sent[0].cwd, "/work/two words");
  assert.deepEqual(h.sent[1].tandem_summary, {version:1, outcome:"failed",
    tools:[{category:"shell", result:"failed", count:1}]});
  assert.ok(!JSON.stringify(h.sent).includes("secret"));
});

test("DSH observes only top-level turns and omits message content", async () => {
  const h = host("dsh.mjs");
  h.plugin(h);
  const session = { header: { id: "s", cwd: "/p" } };
  const emit = (s, type, kind) => h.handlers["session/event"](s, {
    type, data: { turn: 1, reason: { kind }, text: "private" },
  });
  for (const fields of [{ parentSession: "p" }, { origin: "subagent" }, { isSeeded: true }, { cwd: "relative" }]) {
    emit({ header: { ...session.header, ...fields } }, "turn/start");
  }
  emit(session, "user/message");
  emit(session, "turn/start");
  emit(session, "turn/end", "error");
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(h.sent, ["start", "failed"].map(hook_event_name => ({
    hook_event_name, cwd: "/p", session_id: "s/1",
  })));
});

test("DSH delivers a repeated turn once and retries one that failed", async () => {
  const exits = [1];
  const h = host("dsh.mjs", exits);
  h.plugin(h);
  // The host can hand over a new object for the session it already has.
  const emit = async type => {
    exits.push(0);
    h.handlers["session/event"]({ header: { id: "s", cwd: "/p" } }, {
      type, data: { turn: 1, reason: { kind: "completed" } },
    });
    await new Promise(resolve => setImmediate(resolve));
  };
  for (const type of ["turn/start", "turn/start", "turn/start", "turn/end", "turn/end", "turn/start"]) await emit(type);
  assert.deepEqual(h.sent.map(row => row.hook_event_name), ["start", "start", "stop"]);
});
