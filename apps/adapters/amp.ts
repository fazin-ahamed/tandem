// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For Amp (untested against a live Amp). Reports agent runs. A run start alone does not establish a human prompt.
// It sends the thread id and workspace folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

import { fileURLToPath } from "node:url";
import { isAbsolute } from "node:path";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(amp) {
  function workspace() {
    try {
      const value = amp.system?.workspaceRoot;
      const raw = typeof value === "string" ? value : value?.href ?? value?.toString();
      if (typeof raw !== "string" || !raw || raw.includes("\0")) return;
      const root = /^file:/i.test(raw) ? fileURLToPath(raw) : raw;
      return isAbsolute(root) ? root : undefined;
    } catch { return; }
  }
  const report = (event, thread, tandem_at_ms, tandem_turn, root, tandem_summary) => new Promise(done => {
    try {
      if (!thread || !root) return done();
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      const timer = setTimeout(() => done(false), 2500);
      const finish = code => { clearTimeout(timer); done(code === 0 || code === 2); };
      child.on("error", finish);
      child.on("exit", finish);
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({ tandem_at_ms, tandem_turn, tandem_summary, tandem_receipt: globalThis.crypto?.randomUUID?.(), event, session_id: String(thread), cwd: root }));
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
    if (!id || threads.size >= 128 || threads.has(id) || typeof ctx?.thread?.parentThreadID !== "function") return;
    // Reserve before awaiting the parent. An overlapping end must wait for this start.
    const root = workspace();
    if (!root) return;
    const at = Date.now(), turn = globalThis.crypto?.randomUUID?.();
    const pending = (ending.get(id) ?? Promise.resolve()).then(async () => {
      const timeout = AbortSignal.timeout(1000);
      const parent = await Promise.race([
        ctx.thread.parentThreadID(),
        new Promise(resolve => timeout.addEventListener("abort", () => resolve("unknown"), { once: true })),
      ]);
      if (parent !== null) return false;
      return report("start", id, at, turn, root);
    }).catch(() => false);
    const state = { pending, turn, root, message: event.id, ids: new Set(), tools: new Map() };
    threads.set(id, state);
    return pending.then(ok => { if (!ok && threads.get(id) === state) threads.delete(id); });
  });
  amp.on("tool.result", event => {
    const run = threads.get(event?.thread?.id);
    const id = event?.toolUseID;
    if (!run || event.calledByPlugin || typeof id !== "string" || !id || id.length > 256 ||
        run.ids.size >= 1024 || run.ids.has(id)) return;
    run.ids.add(id);
    const category = event.tool === "shell_command" ? "shell" : event.tool === "Read" ? "read" :
      ["edit_file", "create_file"].includes(event.tool) ? "edit" : "other";
    const result = event.status === "done" ? "completed" : event.status === "error" ? "failed" : "unknown";
    const key = category + ":" + result;
    const stat = run.tools.get(key) ?? {category, result, count: 0};
    stat.count++;
    run.tools.set(key, stat);
  });
  amp.on("agent.end", async event => {
    const id = event?.thread?.id;
    const pending = threads.get(id);
    if (!pending || pending.message !== event.id) return;
    threads.delete(id);
    const at = Date.now();
    const outcome = event.status === "done" ? "completed" : event.status === "error" ? "failed" :
      event.status === "cancelled" ? "interrupted" : "unknown";
    const summary = { version: 1, outcome, tools: [...pending.tools.values()] };
    const job = pending.pending.then(ok => ok && report("stop", id, at, pending.turn, pending.root, summary));
    ending.set(id,job);
    try { await job; } finally { if (ending.get(id) === job) ending.delete(id); }
  });
}
