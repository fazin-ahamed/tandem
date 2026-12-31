// SPDX-License-Identifier: AGPL-3.0-only
// Launched by native-agent-replay.py inside the disposable checkout.
import { Tandem } from "./.tandem/pi-durable.mjs";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/chord/context";
import { createModels, createProvider } from "@earendil-works/pi-ai/models";
import { openAIResponsesApi } from "@earendil-works/pi-ai/api/openai-responses.lazy";
import { openaiProvider } from "@earendil-works/pi-ai/providers/openai";
import { AssistantEntry, createRegistry, Harness, MemoryStorage } from "@earendil-works/pi-durable";

const models = createModels();
const registry = createRegistry();
const provider = openaiProvider();
const baseUrl = process.env.LOCAL_URL;
if (new URL(baseUrl).hostname !== "127.0.0.1") throw new Error("Expected local server");
models.setProvider(createProvider({
  id: provider.id, auth: provider.auth, baseUrl, api: openAIResponsesApi(),
  models: provider.getModels().map(model => ({ ...model, baseUrl })),
}));
registry.install(Tandem);
const harness = await Harness.open(new MemoryStorage(), { models, registry }, context);
try {
  const root = await harness.root(context, {
    agent: { cwd: process.cwd(), model: { provider: "openai", modelId: "gpt-5.5" } },
  });
  const submission = await root.submit({ type: "input", content: "prompt-canary" }, context);
  const result = await submission.wait(context);
  if (result.status !== "done") throw new Error("Pi Durable response failed");
  const entry = await root.commit(tx => tx.entry(AssistantEntry, result.answer), context);
  console.log(JSON.stringify(entry.model));
} finally {
  await harness.close(context);
}
