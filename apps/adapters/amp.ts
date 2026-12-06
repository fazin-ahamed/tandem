// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For Amp (untested against a live Amp). Reports your prompts and when the agent finishes.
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
  amp.on("agent.start", event => { report("prompt", event?.thread?.id); report("start", event?.thread?.id); });
  amp.on("agent.end", event => { report("stop", event?.thread?.id); });
}
