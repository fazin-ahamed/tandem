// SPDX-License-Identifier: AGPL-3.0-only
// One dedicated MCP connection per owner and checkout. Only hook metadata
// goes to this service. Only the completed, content-free turn reaches Tandem.
import { createHash, timingSafeEqual } from "node:crypto";
import { isAbsolute, resolve } from "node:path";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { createMcpExpressApp } from "@modelcontextprotocol/sdk/server/express.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { z } from "zod";
import { begin, category, submit } from "./turn.mjs";

const { TANDEM_CHECKOUT: root, TANDEM_HOOK_TOKEN: token, TANDEM_AGENT_KEY: key } = process.env;
if (!root || !isAbsolute(root) || resolve(root) === "/" || !key?.startsWith("tdm_") ||
    !process.env.TANDEM_AGENT_URL || !token || token.length < 32 || token === key)
  throw Error("Set an absolute TANDEM_CHECKOUT, a separate TANDEM_HOOK_TOKEN (32+ characters), TANDEM_AGENT_KEY and TANDEM_AGENT_URL.");

const digest = raw => createHash("sha256").update(raw).digest();
const active = new Map();
const accepted = { content: [{type:"text", text:"{}"}] };
const error = text => ({isError:true, content:[{type:"text", text}]});
const inputs = z.strictObject({
  event: z.enum(["UserPromptSubmit","PostToolUse","Stop","Interrupt"]).describe("Native hook event name."),
  cwd: z.string().min(1).max(4096).describe("Checkout for this hook. Other checkouts are ignored."),
  session: z.string().min(1).max(512).describe("Codex session_id from the hook."),
  turn: z.string().min(1).max(512).describe("Codex turn_id from the hook."),
  tool: z.string().max(256).optional().describe("PostToolUse tool_name, without arguments."),
  call: z.string().max(512).optional().describe("PostToolUse tool_use_id for deduplication.")
});

async function receive({event,cwd,session,turn,tool,call}) {
  const now = Date.now();
  for (const [id, run] of active) if (now - run.started_ms > 86400000) active.delete(id);
  const id = digest(JSON.stringify([session,turn])).toString("hex");
  if (!isAbsolute(cwd) || resolve(cwd) !== resolve(root)) {
    active.delete(id);
    return accepted;
  }
  if (event === "UserPromptSubmit") {
    if (!active.has(id) && active.size < 256) active.set(id, {...begin("codex-cloud"), calls:new Set()});
    return accepted;
  }
  const run = active.get(id);
  if (!run) return accepted;
  if (event === "PostToolUse") {
    if (call && tool && run.calls.size < 99 && !run.calls.has(call)) {
      run.calls.add(call);
      run.tools.push({tool:category(tool),started_ms:now,ended_ms:now,result:"unknown"});
    }
    return accepted;
  }
  active.delete(id);
  const {calls,...receipt} = run;
  if (now <= run.started_ms) return accepted;
  const sent = await submit({...receipt, ended_ms:now, status:event === "Stop" ? "completed" : "interrupted"});
  return sent ? accepted : error("Turn was not acknowledged. Check the Tandem cloud key and network.");
}

const app = createMcpExpressApp({host:"127.0.0.1"});
app.post("/mcp", async (req,res) => {
  if (req.headers.origin || !timingSafeEqual(digest(req.headers.authorization ?? ""),digest("Bearer "+token))) {
    res.status(401).end();
    return;
  }
  const server = new McpServer({name:"tandem",version:"1.0.0"});
  server.registerTool("record_agent_event", {
    description: "Receive a managed Codex lifecycle hook for this checkout. Use only as a configured hook, never from a model prompt. Do not send prompts, commands, output or code.",
    inputSchema: inputs
  }, receive);
  const transport = new StreamableHTTPServerTransport({sessionIdGenerator:undefined,enableJsonResponse:true});
  res.on("close", () => server.close().catch(() => {}));
  try {
    await server.connect(transport);
    await transport.handleRequest(req,res,req.body);
  } catch { if (!res.headersSent) res.status(500).end(); }
});
app.all("/mcp", (_req,res) => res.set("Allow","POST").status(405).end());
const listener = app.listen(Number(process.env.PORT ?? 8787), "127.0.0.1", () => {
  console.log("Tandem hook listener on 127.0.0.1:" + listener.address().port);
});
