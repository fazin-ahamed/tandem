// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// OpenCode V2 server plugin. Inbox items do not establish a human origin.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";

const COMMAND = __TANDEM_COMMAND__;
const endpoints = {
  "session.execution.succeeded": "completed",
  "session.execution.failed": "failed",
  "session.execution.interrupted": "interrupted",
};
const types = ["session.execution.started", ...Object.keys(endpoints), "session.tool.input.started",
  "session.tool.success", "session.tool.failed", "session.step.ended"];
const token = (domain, id) => createHash("sha256").update(domain + ":" + id).digest("hex").slice(0, 32);
const same = (a, b) => Boolean(typeof a?.directory === "string" && a.directory &&
  a.directory === b?.directory && a.workspaceID === b.workspaceID);
async function within(work, ms) {
  let timer;
  try { return await Promise.race([work, new Promise(resolve => { timer = setTimeout(resolve, ms); })]); }
  finally { clearTimeout(timer); }
}
const category = name => name === "bash" ? "shell" : name === "read" ? "read" :
  ["edit", "write", "apply_patch"].includes(name) ? "edit" : "other";

function deliver(body, retry = true) {
  return new Promise(done => {
    const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    let settled = false;
    const timer = setTimeout(() => { settled = true; done(); }, 1500);
    const finish = code => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (retry && code === 1) deliver(body, false).then(done, done);
      else done();
    };
    child.on("exit", finish);
    child.on("error", () => finish());
    child.stdin.on("error", () => {});
    child.stdin.end(body);
    child.unref();
  });
}

export default {
  id: "tandem-recorder",
  async setup(ctx) {
    const controller = new AbortController();
    const running = new Map();
    const sending = new Set();
    let lookups = 0;

    // Some executions have no location on the envelope. Resolve the exact
    // session at BOTH ends. Never borrow a neighbouring chat's directory.
    async function observe(ev) {
      const { data, type, durable, created } = ev;
      const id = data?.sessionID;
      if (typeof id !== "string" || !id || id.length > 200 || durable?.aggregateID !== id ||
          !Number.isSafeInteger(durable.seq) || durable.seq < 0 || !Number.isSafeInteger(created) ||
          typeof ev.id !== "string" || !ev.id.startsWith("evt_") || ev.id.length > 256) return;
      const start = type === "session.execution.started";
      let run = running.get(id);
      if (run && durable.seq <= run.seq) return;
      if (!start && !run) return;
      if (ev.location && !same(ctx.location, ev.location)) { running.delete(id); return; }
      if (run) {
        if (created < run.at) { running.delete(id); return; }
        run.seq = durable.seq;
      }
      if (!start && !Object.hasOwn(endpoints, type)) {
        if (type === "session.step.ended" && durable.version === 1) {
          const t = data.tokens;
          if (![t?.input, t?.output].every(n => Number.isSafeInteger(n) && n >= 0 && n <= 1e9)) run.partial = true;
          else { run.input += t.input; run.output += t.output; run.usage = true; }
        } else if (typeof data.id === "string" && data.id.length <= 256) {
          if (type === "session.tool.input.started" && durable.version === 1 && run.calls.size < 128) {
            run.calls.set(data.id, category(data.name));
          } else if (durable.version === 2 && (type === "session.tool.success" || type === "session.tool.failed")) {
            const kind = run.calls.get(data.id) ?? "other";
            run.calls.delete(data.id);
            if (data.executed !== true) return;
            const result = type === "session.tool.success" ? "completed" : "failed";
            const key = kind + ":" + result;
            const count = run.tools.get(key) ?? { category: kind, result, count: 0 };
            if (count.count < 10000) count.count++;
            run.tools.set(key, count);
          }
        }
        return;
      }
      running.delete(id);
      if (durable.version !== 1 || sending.size >= 64 || running.size >= 256) return;
      // The API cannot cancel a registry lookup. Bound both the head-of-line
      // delay and the number that may remain unresolved after a timeout.
      if (lookups >= 8) return;
      lookups++;
      const query = Promise.resolve().then(() => ctx.session.get({ sessionID: id })).finally(() => lookups--);
      const session = await within(query, 500);
      if (session?.id !== id || !same(session.location, ctx.location) ||
          (session.parentID != null && (typeof session.parentID !== "string" || !session.parentID))) return;
      const identity = (session.parentID ? "child:oc2:" : "oc2:") + id;
      if (start) {
        run = { turn: token("turn", ev.id), seq: durable.seq, at: created, identity, parent: session.parentID,
          input: 0, output: 0, calls: new Map(), tools: new Map() };
        running.set(id, run);
      } else if (run.identity !== identity || run.parent !== session.parentID) return;
      const summary = start ? undefined : {
        version: 1, outcome: endpoints[type], tools: [...run.tools.values()],
        ...(run.usage && !run.partial && run.input <= 1e9 && run.output <= 1e9
          ? { input_tokens: run.input, output_tokens: run.output } : {}),
      };
      const body = JSON.stringify({ event: start ? "start" : "stop", session_id: identity, cwd: session.location.directory,
        tandem_at_ms: created, tandem_turn: run.turn, tandem_receipt: token("receipt", ev.id), tandem_summary: summary });
      const sendingNow = Promise.resolve(run.startDelivery).then(() => deliver(body))
        .catch(() => {}).finally(() => sending.delete(sendingNow));
      if (start) run.startDelivery = sendingNow;
      sending.add(sendingNow);
    }
    const subscribed = (async () => {
      for await (const ev of ctx.event.subscribe({ types, signal: controller.signal })) {
        try { await observe(ev); } catch { /* A missing registry entry cannot authorize a callback. */ }
      }
    })().catch(() => {});
    return async () => {
      controller.abort();
      await within(subscribed.then(() => Promise.allSettled(sending)), 1500);
    };
  },
};
