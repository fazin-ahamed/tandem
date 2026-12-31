// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from "node:child_process";
import { AgentDoc, ProviderDoc, GenerationTask, defineExtension, hook } from "@earendil-works/pi-durable";

// The host installs this extension in its registry. Observe each model call,
// including tool loops. A user message in a durable queue is not human time.
async function report(event, api, context) {
  try {
    const [agent, provider] = await Promise.all([
      api.snapshot(AgentDoc, api.conversationId, context),
      api.snapshot(ProviderDoc, api.conversationId, context),
    ]);
    if (!agent?.cwd || !provider?.sessionId) return;
    const input = JSON.stringify({ hook_event_name: event, session_id: provider.sessionId, cwd: agent.cwd });
    await new Promise(resolve => {
      const child = spawn(process.env.TANDEM_BIN || "tandem", ["hook", "pi-durable", "--managed"],
        { stdio: ["pipe", "ignore", "ignore"], windowsHide: true, timeout: 1500 });
      child.once("error", resolve);
      child.once("close", resolve);
      child.stdin.on("error", () => {});
      child.stdin.end(input);
    });
  } catch { /* The host can keep working when local reporting is unavailable. */ }
}

export const Tandem = defineExtension({
  name: "tandem",
  hooks: [hook(GenerationTask, {
    async beforeRequest(_request, api, context) {
      await report("start", api, context);
      return undefined;
    },
    async afterResponse(message, api, context) {
      const outcome = message.stopReason === "error" ? "failed" : message.stopReason === "aborted" ? "unknown" : "stop";
      await report(outcome, api, context);
    },
  })],
});
