// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
// For opencode (and Kilo). Reports your prompts and when a session goes busy or idle, so Tandem can count your time.
// It sends the session id and project folder to the local recorder, never prompts, replies or code.
import { spawn } from "node:child_process";

const COMMAND = __TANDEM_COMMAND__;

export const TandemPlugin = async ({ directory, client }) => {
  const busy = new Map();
  const roots = new Map();
  const queues = new Map();

  // Never cache a failed, partial or mismatched lookup as a root. The next
  // event retries, but cannot retrospectively turn a missed prompt into input.
  const isRoot = async id => {
    if (roots.has(id)) return roots.get(id);
    const signal = AbortSignal.timeout(1000);
    const result = await Promise.race([
      client.session.get({ path: { id }, signal }),
      new Promise(resolve => signal.addEventListener("abort", () => resolve(null), { once: true })),
    ]);
    if (result?.error || result?.data?.id !== id) return undefined;
    const parent = result.data.parentID;
    if (parent != null && (typeof parent !== "string" || !parent)) return undefined;
    if (roots.size >= 512) roots.delete(roots.keys().next().value);
    roots.set(id, parent == null);
    return parent == null;
  };

  const send = (payload, retry = true) => new Promise(done => {
    const child = spawn(COMMAND[0], COMMAND.slice(1), { detached: true, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    let ended = false;
    const timer = setTimeout(() => { ended = true; done(); }, 2500);
    const finish = () => { clearTimeout(timer); done(); };
    child.on("exit", code => {
      if (!ended && retry && code === 1 && payload.tandem_receipt) {
        clearTimeout(timer);
        send(payload, false).then(done, done);
      } else finish();
    });
    child.on("error", finish);
    child.stdin.on("error", () => {});
    child.stdin.end(JSON.stringify(payload));
    child.unref();
  });

  // Capture occurrence before any async lookup. Only a positive root lookup
  // can authorize a prompt. A missed lookup cannot erase a machine run.
  const report = (event, id, word_count, tandem_turn) => {
    const payload = { event, word_count, tandem_turn, tandem_at_ms: Date.now(),
      tandem_receipt: globalThis.crypto?.randomUUID?.(), session_id: id, cwd: directory };
    const job = (queues.get(id) ?? Promise.resolve()).then(async () => {
      if (event === "prompt" && !await isRoot(id)) return;
      await send(payload);
    }).catch(() => {}).finally(() => {
      if (queues.get(id) === job) queues.delete(id);
    });
    queues.set(id,job);
  };

  return {
    "chat.message": async (input, output) => {
      // The run subcommand also sends plain text for automated jobs.
      // Keep the session lifecycle, but don't infer a person from that text.
      if (typeof process !== "undefined" && process.argv?.includes("run", 2)) return;
      const parts = output?.parts ?? [];
      // Compaction and other automatic follow-ups send only synthetic parts.
      if (!input?.sessionID || !Array.isArray(parts)) return;
      const visible = parts.filter(part => part?.type === "text" && !part.synthetic && !part.ignored);
      if (!visible.length) return;
      const words = visible.every(p => typeof p.text === "string")
        ? Math.min(10000, visible.reduce((n, p) => n + (p.text.match(/\S+/gu)?.length ?? 0), 0)) : undefined;
      report("prompt", input.sessionID, words);
    },
    event: async ({ event }) => {
      if (event?.type !== "session.status") return;
      const { sessionID, status } = event.properties ?? {};
      if (!sessionID) return;
      if (status?.type === "idle") {
        const turn = busy.get(sessionID);
        if (busy.delete(sessionID)) report("stop", sessionID, undefined, turn);
      } else if (status?.type === "busy" && !busy.has(sessionID)) {
        const turn = globalThis.crypto?.randomUUID?.();
        busy.set(sessionID,turn);
        report("start", sessionID, undefined, turn);
      }
    },
  };
};
