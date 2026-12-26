// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For Amp (untested against a live Amp). Reports agent runs. A run start alone does not establish a human prompt.
// It sends the thread id and workspace folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(amp) {
  const report = (event, thread) => {
    try {
      const root = String(amp.system?.workspaceRoot ?? "").replace(/^file:\/\//, "");
      if (!thread || !root) return;
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      child.on("error", () => {});
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({ event, session_id: String(thread), cwd: decodeURIComponent(root) }));
      child.unref();
    } catch {
      // Tracking must never break the agent.
    }
  };
  // A thread start has no reliable human origin. Keep top-level machine
  // runs, and pair stops only with starts we actually reported.
  const running = new Set();
  amp.on("agent.start", async (event, ctx) => {
    const id = event?.thread?.id;
    if (!id || typeof ctx?.thread?.parentThreadID !== "function") return;
    try {
      if (await ctx.thread.parentThreadID() != null || running.has(id)) return;
      running.add(id);
      report("start", id);
    } catch {}
  });
  amp.on("agent.end", async event => {
    const id = event?.thread?.id;
    if (running.delete(id)) report("stop", id);
  });
}
