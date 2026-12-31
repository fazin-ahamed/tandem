// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For pi and oh-my-pi. Reports when you send a prompt and when the agent finishes, so Tandem can count your time.
// The recorder can also keep opt-in daily tool and usage totals. Never forward messages, tool arguments, or results.
import { spawn } from "node:child_process";

import { createHash } from "node:crypto";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(pi) {
  // Wait briefly for the local commit. A timeout leaves the result unknown. Headless runs exit right after the agent finishes,
  // so the handlers return this and the harness waits for it, never longer than half a second.
  const report = (event, ctx, word_count, tandem_turn, tandem_summary) => new Promise(done => {
    try {
      // Child lifecycle is machine evidence. Only top-level interactive input can be human.
      const session = sessionOf(ctx);
      if (!session || !ctx?.cwd) return done();
      const receipt = globalThis.crypto?.randomUUID?.();
      const payload = JSON.stringify({ event, word_count, tandem_at_ms: Date.now(), tandem_turn, tandem_summary,
        tandem_receipt: receipt, session_id: session, cwd: String(ctx.cwd) });
      const timer = setTimeout(() => finish(), 500);
      let ended = false;
      const finish = () => { ended = true; clearTimeout(timer); done(); };
      const send = retry => {
        try {
          const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
          child.on("exit", code => {
            if (!ended && code === 1 && retry) send(false);
            else finish();
          });
          child.on("error", finish);
          child.stdin.on("error", () => {});
          child.stdin.end(payload);
          child.unref();
        } catch { finish(); }
      };
      send(Boolean(receipt));
    } catch {
      done(); // Tracking must never break the agent.
    }
  });
  // Every handler resolves to nothing, so your input and the agent run pass through untouched.
  const active = new Map();
  const sessionOf = ctx => {
    const id = ctx?.sessionManager?.getSessionId?.();
    if (typeof id !== "string" || !id || id.length > 512 || typeof ctx?.cwd !== "string" || !ctx.cwd) return;
    const role = ctx?.agent?.kind === "sub" ? "child:" : "root:";
    return role + createHash("sha256").update(JSON.stringify([ctx.cwd, id])).digest("hex");
  };
  const stopping = new Map();
  // Keep bounded counters in memory until the same run stops. No command,
  // arguments, provider response or tool output enters the receipt.
  pi.on("tool_execution_end", (event, ctx) => {
    const run = active.get(sessionOf(ctx));
    if (!run || !event || typeof event.toolCallId !== "string" || !event.toolCallId ||
        event.toolCallId.length > 256 || run.ids.size >= 1024 || run.ids.has(event.toolCallId)) return;
    run.ids.add(event.toolCallId);
    const category = event.toolName === "bash" ? "shell" : event.toolName === "read" ? "read" :
      ["write", "edit"].includes(event.toolName) ? "edit" : "other";
    const result = event.isError === true ? "failed" : event.isError === false ? "completed" : "unknown";
    const key = category + ":" + result;
    const stat = run.tools.get(key) ?? {category, result, count: 0};
    stat.count++;
    run.tools.set(key, stat);
  });
  pi.on("message_end", (event, ctx) => {
    const run = active.get(sessionOf(ctx));
    const msg = event?.message;
    if (!run || msg?.role !== "assistant") return;
    run.reason = msg.stopReason;
    const {input, output} = msg.usage ?? {};
    if (![input, output].every(n => Number.isSafeInteger(n) && n >= 0 && n <= 1e9)) {
      run.missing = true;
      return;
    }
    run.input += input;
    run.output += output;
    run.usage = true;
  });
  const stop = (event, ctx) => {
    const session = sessionOf(ctx);
    const run = active.get(session);
    if (!active.delete(session)) return stopping.get(session);
    const reason = run.reason;
    const outcome = event?.aborted === true || reason === "aborted" ? "interrupted" :
      reason === "error" ? "failed" : reason === "stop" ? "completed" : "unknown";
    const usage = run.usage && !run.missing && run.input + run.output > 0 && run.input <= 1e9 && run.output <= 1e9;
    const summary = run.tools.size || usage || outcome !== "unknown" ? {
      version: 1, outcome, tools: [...run.tools.values()],
      ...(usage ? {input_tokens:run.input, output_tokens:run.output} : {}),
    } : undefined;
    const job = report("stop", ctx, undefined, run.turn, summary).finally(() => {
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
    if (!session || active.has(session) || active.size >= 128) return;
    const turn = globalThis.crypto?.randomUUID?.();
    active.set(session, {turn, tools:new Map(), ids:new Set(), input:0, output:0});
    return report("start", ctx, undefined, turn);
  });
  pi.on("agent_end", stop);
  // New Pi can also settle an aborted run before another end callback.
  pi.on("agent_settled", (event, ctx) => event?.aborted === true ? stop(event, ctx) : undefined);
  // Covers a session closed mid-run. oh-my-pi's headless mode doesn't wait for agent_end, but it does wait here,
  // so this also holds the exit until the stop report has gone.
  pi.on("session_shutdown", stop);
}
