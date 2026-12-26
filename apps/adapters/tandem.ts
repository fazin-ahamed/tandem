// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For pi and oh-my-pi. Reports when you send a prompt and when the agent finishes, so Tandem can count your time.
// It sends the session id and project folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(pi) {
  // Wait briefly for the local commit. A timeout leaves the result unknown. Headless runs exit right after the agent finishes,
  // so the handlers return this and the harness waits for it, never longer than half a second.
  const report = (event, ctx, word_count) => new Promise(done => {
    try {
      // oh-my-pi also loads extensions into subagent sessions. Only your own session counts.
      const session = ctx?.agent?.kind === "sub" ? undefined : ctx?.sessionManager?.getSessionId?.();
      if (!session || !ctx?.cwd) return done();
      const timer = setTimeout(done, 500);
      const finish = () => { clearTimeout(timer); done(); };
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      child.on("exit", finish);
      child.on("error", finish);
      child.stdin.on("error", finish);
      child.stdin.end(JSON.stringify({ event, word_count, tandem_receipt: globalThis.crypto?.randomUUID?.(), session_id: String(session), cwd: String(ctx.cwd) }));
      child.unref();
    } catch {
      done(); // Tracking must never break the agent.
    }
  });
  // Every handler resolves to nothing, so your input and the agent run pass through untouched.
  const active = new Set();
  const sessionOf = ctx => ctx?.agent?.kind === "sub" ? undefined : ctx?.sessionManager?.getSessionId?.();
  let stopping = Promise.resolve();
  const stop = (_event, ctx) => {
    if (!active.delete(sessionOf(ctx))) return stopping;
    stopping = report("stop", ctx);
    return stopping;
  };
  // Pi may emit "interactive" even for command-line input. Require a UI too.
  // OMP also tells us its mode. RPC, print, JSON and unknown modes are not the TUI.
  pi.on("input", (message, ctx) => {
    if (message?.source !== "interactive" || ctx?.hasUI !== true ||
        (ctx.mode !== undefined && ctx.mode !== "tui")) return;
    const words = typeof message.text === "string" ? Math.min(10000, message.text.match(/\S+/gu)?.length ?? 0) : undefined;
    return report("prompt", ctx, words);
  });
  pi.on("agent_start", (_event, ctx) => {
    const session = sessionOf(ctx);
    if (!session || active.has(session)) return;
    active.add(session);
    return report("start", ctx);
  });
  pi.on("agent_end", stop);
  // Covers a session closed mid-run. oh-my-pi's headless mode doesn't wait for agent_end, but it does wait here,
  // so this also holds the exit until the stop report has gone.
  pi.on("session_shutdown", stop);
}
