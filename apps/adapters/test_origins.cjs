// SPDX-License-Identifier: AGPL-3.0-only
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");

// Execute the installed plugin source. Only the child process and the host API are fake.
function host(file, exit = 0, argv = []) {
  const sent = [], handlers = {};
  const source = readFileSync(require.resolve("./" + file), "utf8")
    .replace(/^import .*$/m, "").replace(/export (default|const TandemPlugin =)/, "plugin =");
  const plugin = runInNewContext(source, {
    process: { argv }, crypto:require("node:crypto").webcrypto,
    __TANDEM_COMMAND__: ["tandem"], setTimeout, clearTimeout, AbortSignal,
    spawn: () => ({
      on(event, f) { if (event === "exit") Promise.resolve().then(() => f(exit)); }, unref() {},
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
  assert.deepEqual(h.sent.map(({tandem_receipt,tandem_at_ms,tandem_turn,...payload})=>payload), ["start", "stop", "prompt"].map(event => ({ event, session_id: "one", cwd: "/p", ...(event === "prompt" ? {word_count:1} : {}) })));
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
  for (const parentThreadID of [undefined, () => { throw Error(); }, () => "parent", () => null]) {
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
