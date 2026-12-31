// Managed by tandem setup. SPDX-License-Identifier: AGPL-3.0-only
import { definePlugin } from "@capy/plugin-sdk";
import { createHash, randomUUID } from "node:crypto";
import { writeFile, readFile, rename, unlink, mkdir, stat } from "node:fs/promises";
import { join } from "node:path";

// Capy supplies cloud environment variables to a login shell only. The two
// credentials stay inside the uploader and are never returned to the plugin.
const uploader = __TANDEM_UPLOAD__;

async function report(ctx, edge) {
  if (!ctx.repoDir || !ctx.threadId || ctx.parentThreadId || ctx.threadId !== ctx.rootThreadId) return;
  const session = createHash("sha256").update(JSON.stringify([ctx.repoDir, ctx.threadId])).digest("hex");
  if (ctx.machineKind === "device") {
    await ctx.exec("tandem", ["hook", "capy", "--managed"], {
      input: JSON.stringify({ session_id: session, cwd: ctx.repoDir, hook_event_name: edge }),
      timeoutMs: 2000,
    });
    return;
  }
  if (ctx.machineKind !== "cloud") return;
  const file = join(ctx.pluginDataDir, session);
  const temp = join(ctx.pluginDataDir, randomUUID());
  const now = Date.now();
  if (edge === "start") {
    await mkdir(ctx.pluginDataDir, { recursive: true, mode: 0o700 });
    await writeFile(temp, JSON.stringify({ id: randomUUID(), at: now }), { flag: "wx", mode: 0o600 });
    await rename(temp, file);
    return;
  }
  await rename(file, temp);
  try {
    if ((await stat(temp)).size > 256) return;
    const {id, at} = JSON.parse(await readFile(temp, "utf8"));
    if (!Number.isSafeInteger(at) || now <= at || now - at > 86400000 || !/^[0-9a-f-]{36}$/.test(id)) return;
    const input = JSON.stringify({ provider: "capy-cloud", run_id: id, started_ms: at, ended_ms: now, status: "completed", tools: [] });
    await ctx.exec("bash", ["-lc", 'exec node --input-type=module -e "$1"', "tandem", uploader], { input, timeoutMs: 4500 });
  } finally { await unlink(temp); }
}

export default definePlugin({
  name: "tandem-recorder",
  hooks: {
    userPrompt: async (_event, ctx) => { await report(ctx, "start").catch(() => {}); },
    stop: async (_event, ctx) => { await report(ctx, "stop").catch(() => {}); },
  },
});
