// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For pi and oh-my-pi. Reports when you send a prompt and when the agent finishes, so Tandem can count your time.
// It sends the session id and project folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export default function tandem(pi) {
  // Settles once the report is handed to the recorder process. Headless runs exit right after the agent finishes,
  // so the handlers return this and the harness waits for it, never longer than half a second.
  const report = (event, ctx) => new Promise(done => {
    try {
      // oh-my-pi also loads extensions into subagent sessions. Only your own session counts.
      const session = ctx?.agent?.kind === "sub" ? undefined : ctx?.sessionManager?.getSessionId?.();
      if (!session || !ctx?.cwd) return done();
      const timer = setTimeout(done, 500);
      const finish = () => { clearTimeout(timer); done(); };
      const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      child.on("error", finish);
      child.stdin.on("error", finish);
      child.stdin.end(JSON.stringify({ event, session_id: String(session), cwd: String(ctx.cwd) }), finish);
      child.unref();
    } catch {
      done(); // Tracking must never break the agent.
    }
  });
  // Every handler resolves to nothing, so your input and the agent run pass through untouched.
  let prompted = false; // pi fires "input" in headless mode too, so each prompt must be reported once
  let running = false;
  let stopping = Promise.resolve();
  const stop = (_event, ctx) => {
    if (!running) return stopping;
    running = prompted = false;
    stopping = report("stop", ctx);
    return stopping;
  };
  // "extension" input is another extension talking, not you.
  pi.on("input", (message, ctx) => {
    if (message?.source === "extension") return undefined;
    prompted = true;
    return report("prompt", ctx);
  });
  // Headless oh-my-pi runs take the prompt from the command line and never emit "input".
  pi.on("before_agent_start", (event, ctx) =>
    (!prompted && ctx?.mode === "print" && event?.reason !== "revive" ? report("prompt", ctx) : undefined));
  pi.on("agent_start", (_event, ctx) => { running = true; return report("start", ctx); });
  pi.on("agent_end", stop);
  // Covers a session closed mid-run. oh-my-pi's headless mode doesn't wait for agent_end, but it does wait here,
  // so this also holds the exit until the stop report has gone.
  pi.on("session_shutdown", stop);
}
