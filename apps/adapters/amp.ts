// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For Amp (untested against a live Amp). Reports agent runs. A run start alone does not establish a human prompt.
// It sends the thread id and workspace folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(amp) {
  const report = (event, thread, tandem_at_ms, tandem_turn) => new Promise(done => {
    try {
      const root = String(amp.system?.workspaceRoot ?? "").replace(/^file:\/\//, "");
      if (!thread || !root) return done();
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      const timer = setTimeout(() => done(false), 2500);
      const finish = code => { clearTimeout(timer); done(code === 0 || code === 2); };
      child.on("error", finish);
      child.on("exit", finish);
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({ tandem_at_ms, tandem_turn, tandem_receipt: globalThis.crypto?.randomUUID?.(), event, session_id: String(thread), cwd: decodeURIComponent(root) }));
      child.unref();
    } catch {
      done();
      // Tracking must never break the agent.
    }
  });
  // A thread start has no reliable human origin. Keep top-level machine
  // runs, and pair stops only with starts we actually reported.
  const threads = new Map();
  const ending = new Map();
  amp.on("agent.start", (event, ctx) => {
    const id = event?.thread?.id;
    if (!id || threads.has(id) || typeof ctx?.thread?.parentThreadID !== "function") return;
    // Reserve before awaiting the parent. An overlapping end must wait for this start.
    const at = Date.now(), turn = globalThis.crypto?.randomUUID?.();
    const pending = (ending.get(id) ?? Promise.resolve()).then(async () => {
      const timeout = AbortSignal.timeout(1000);
      const parent = await Promise.race([
        ctx.thread.parentThreadID(),
        new Promise(resolve => timeout.addEventListener("abort", () => resolve("unknown"), { once: true })),
      ]);
      if (parent != null) return false;
      return report("start", id, at, turn);
    }).catch(() => false);
    const state = { pending, turn };
    threads.set(id, state);
    return pending.then(ok => { if (!ok && threads.get(id) === state) threads.delete(id); });
  });
  amp.on("agent.end", async event => {
    const id = event?.thread?.id;
    const pending = threads.get(id);
    if (!pending) return;
    threads.delete(id);
    const at = Date.now();
    const job = pending.pending.then(ok => ok && report("stop", id, at, pending.turn));
    ending.set(id,job);
    try { await job; } finally { if (ending.get(id) === job) ending.delete(id); }
  });
}
