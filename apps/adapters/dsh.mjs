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
    child.on("error", () => done(false));
    child.on("close", code => done(code === 0));
    child.stdin.on("error", () => {});
    child.stdin.end(body);
  });
}

export function apply(ctx) {
  // Serialize each session's deliveries without blocking the agent. Never read
  // messages or treat a queued turn as evidence that a person is present.
  const pending = new Map();
  // The last edge delivered for each turn, so a repeated event adds nothing.
  const seen = new Map();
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
    const lane = JSON.stringify([header.cwd, header.id]);
    const key = JSON.stringify([lane, turn]);
    const prior = pending.get(lane) ?? Promise.resolve();
    const next = prior.then(async () => {
      const last = seen.get(key);
      if (last && (edge === "start" || last !== "start")) return;
      if (!await send(body)) return;
      seen.set(key, edge);
      if (seen.size > 1024) seen.delete(seen.keys().next().value);
    }).catch(() => {});
    pending.set(lane, next);
    void next.then(() => { if (pending.get(lane) === next) pending.delete(lane); });
  });
}
