// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For pi and oh-my-pi. Reports when you send a prompt and when the agent finishes, so Tandem can count your time.
// It sends the session id and project folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(pi) {
  // Wait briefly for the local commit. A timeout leaves the result unknown. Headless runs exit right after the agent finishes,
  // so the handlers return this and the harness waits for it, never longer than half a second.
  const report = (event, ctx, word_count, tandem_turn) => new Promise(done => {
    try {
      // Child lifecycle is machine evidence. Only top-level interactive input can be human.
      const session = sessionOf(ctx);
      if (!session || !ctx?.cwd) return done();
      const timer = setTimeout(done, 500);
      const finish = () => { clearTimeout(timer); done(); };
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      child.on("exit", finish);
      child.on("error", finish);
      child.stdin.on("error", finish);
      child.stdin.end(JSON.stringify({ event, word_count, tandem_at_ms: Date.now(), tandem_turn, tandem_receipt: globalThis.crypto?.randomUUID?.(), session_id: String(session), cwd: String(ctx.cwd) }));
      child.unref();
    } catch {
      done(); // Tracking must never break the agent.
    }
  });
  // Every handler resolves to nothing, so your input and the agent run pass through untouched.
  const active = new Map();
  const sessionOf = ctx => {
    const id = ctx?.sessionManager?.getSessionId?.();
    if (!id) return;
    if (ctx?.agent?.kind === "sub") return "child:" + id;
    return /^(child|root):/.test(id) ? "root:" + id : String(id);
  };
  const stopping = new Map();
  const stop = (_event, ctx) => {
    const session = sessionOf(ctx);
    const turn = active.get(session);
    if (!active.delete(session)) return stopping.get(session);
    const job = report("stop", ctx, undefined, turn).finally(() => {
      if (stopping.get(session) === job) stopping.delete(session);
    });
    stopping.set(session, job);
    return job;
  };
  // Pi may emit "interactive" even for command-line input. Require a UI too.
  // OMP also tells us its mode. RPC, print, JSON and unknown modes are not the TUI.
  pi.on("input", (message, ctx) => {
    if (ctx?.agent?.kind === "sub" || message?.source !== "interactive" || ctx?.hasUI !== true ||
        (ctx.mode !== undefined && ctx.mode !== "tui")) return;
    const words = typeof message.text === "string" ? Math.min(10000, message.text.match(/\S+/gu)?.length ?? 0) : undefined;
    return report("prompt", ctx, words);
  });
  pi.on("agent_start", (_event, ctx) => {
    const session = sessionOf(ctx);
    if (!session || active.has(session)) return;
    const turn = globalThis.crypto?.randomUUID?.();
    active.set(session,turn);
    return report("start", ctx, undefined, turn);
  });
  pi.on("agent_end", stop);
  // Covers a session closed mid-run. oh-my-pi's headless mode doesn't wait for agent_end, but it does wait here,
  // so this also holds the exit until the stop report has gone.
  pi.on("session_shutdown", stop);
}
