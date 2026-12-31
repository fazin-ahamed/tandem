// SPDX-License-Identifier: AGPL-3.0-only
export default function tandem(amp) {
  if (!process.env.TANDEM_AGENT_KEY) return;
  const runs = new Map();
  async function isRoot(ctx) {
    try {
      const timeout = AbortSignal.timeout(1000);
      const parent = await Promise.race([
        ctx.thread.parentThreadID(),
        new Promise(resolve => timeout.addEventListener("abort", () => resolve("unknown"), {once:true})),
      ]);
      return parent === null;
    } catch { return false; }
  }
  amp.on("agent.start", async (event, ctx) => {
    const id = event.thread?.id;
    if (!id || !event.id || runs.has(id) || runs.size >= 128) return;
    const run = { message: event.id, turn: begin("amp-orb"), calls: new Map(), root: isRoot(ctx) };
    runs.set(id, run);
    if (!await run.root && runs.get(id) === run) runs.delete(id);
  });
  amp.on("tool.call", event => {
    const calls = runs.get(event.thread?.id)?.calls;
    if (calls && !event.calledByPlugin && event.toolUseID && calls.size < 99 && !calls.has(event.toolUseID))
      calls.set(event.toolUseID, {started_ms: Date.now(), tool: category(event.tool)});
  });
  amp.on("tool.result", event => {
    const run = runs.get(event.thread?.id);
    const call = run?.calls.get(event.toolUseID);
    if (!call || event.calledByPlugin || call.ended_ms) return;
    call.ended_ms = Date.now();
    call.result = event.status === "done" ? "ok" : event.status === "error" ? "error" : "unknown";
    run.turn.tools.push(call);
  });
  amp.on("agent.end", async event => {
    const run = runs.get(event.thread?.id);
    if (!run || run.message !== event.id) return;
    runs.delete(event.thread.id);
    // The end callback can arrive before Amp resolves the parent thread.
    const ended_ms = Date.now();
    if (!await run.root || ended_ms <= run.turn.started_ms) return;
    const status = event.status === "done" ? "completed" : event.status === "error" ? "failed" :
      event.status === "cancelled" ? "interrupted" : "unknown";
    try {
      if (!await submit({...run.turn, ended_ms, status})) amp.logger?.log("Tandem could not send this turn.");
    } catch { /* Never change the agent's result. */ }
  });
}
