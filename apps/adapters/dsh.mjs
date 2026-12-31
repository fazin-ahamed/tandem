// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// Observe live DSH session events in the plugin host. Tools keep their normal sandbox.
import { spawn } from "node:child_process";
import { isAbsolute } from "node:path";

const command = __TANDEM_COMMAND__;
export const name = "tandem-recorder";

function send(body) {
  return new Promise(done => {
    const child = spawn(command[0], command.slice(1), {
      stdio: ["pipe", "ignore", "ignore"], windowsHide: true, timeout: 1500,
    });
    child.on("error", done);
    child.on("close", done);
    child.stdin.on("error", () => {});
    child.stdin.end(body);
  });
}

export function apply(ctx) {
  // Serialize each session's deliveries without blocking the agent. Never read
  // messages or treat a queued turn as evidence that a person is present.
  const pending = new WeakMap();
  ctx.on("session/event", (session, event) => {
    if (event?.type !== "turn/start" && event?.type !== "turn/end") return;
    const header = session?.header;
    if (!header?.id || header.origin || header.parentSession || header.isSeeded ||
        typeof header.cwd !== "string" || !isAbsolute(header.cwd)) return;
    const turn = event.data?.turn;
    if (!Number.isSafeInteger(turn) || turn < 1) return;
    const reason = event.data.reason?.kind;
    const edge = event.type === "turn/start" ? "start" :
      reason === "completed" ? "stop" : reason === "error" ? "failed" : "unknown";
    const body = JSON.stringify({
      hook_event_name: edge, cwd: header.cwd, session_id: header.id + "/" + turn,
    });
    const prior = pending.get(session) ?? Promise.resolve();
    pending.set(session, prior.then(() => send(body)).catch(() => {}));
  });
}
