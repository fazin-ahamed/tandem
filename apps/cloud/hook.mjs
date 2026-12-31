// SPDX-License-Identifier: AGPL-3.0-only
// Command hooks run as separate processes. Keep only a random turn id,
// timestamps and coarse tool outcomes between calls. No session transcript.
import { mkdirSync, readFileSync, renameSync, writeFileSync, unlinkSync, lstatSync, appendFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const beforeSubmit = process.argv[2] === "beforeSubmitPrompt";
async function main() {
  const key = process.env.TANDEM_AGENT_KEY;
  if (!key || (provider === "claude-cloud" && process.env.CLAUDE_CODE_REMOTE !== "true")) return;
  const input = [];
  let bytes = 0;
  for await (const part of process.stdin) {
    if ((bytes += part.length) > 16 * 1024 * 1024) return;
    input.push(part);
  }
  const e = JSON.parse(Buffer.concat(input).toString());
  if (e.agent_id || e.parent_session_id || e.subagent_id) return;
  const phase = e.hook_event_name;
  const session = provider === "cursor-cloud" ? e.generation_id : e.session_id;
  if (typeof session !== "string" || !session || session.length > 512) return;
  const hash = value => createHash("sha256").update(value).digest("hex");
  const root = join(tmpdir(), "tandem-" + hash(key + provider));
  mkdirSync(root, {recursive:true, mode:0o700});
  const dir = lstatSync(root);
  if (!dir.isDirectory() || dir.uid !== process.getuid() || (dir.mode & 0o077)) return;
  // A delayed interrupt for one Claude prompt must not close its successor.
  const prompt = provider === "claude-cloud" && typeof e.prompt_id === "string" ? e.prompt_id : "";
  const file = join(root, hash(JSON.stringify([session, prompt])));
  const now = Date.now();
  if (phase === "UserPromptSubmit" || phase === "beforeSubmitPrompt") {
    const turn = begin(provider);
    const scratch = join(root, turn.run_id);
    writeFileSync(scratch, JSON.stringify(turn) + "\n", {flag:"wx", mode:0o600});
    renameSync(scratch, file);
    return;
  }
  const info = lstatSync(file);
  if (!info.isFile() || info.size > 32768) return;
  if (["PostToolUse", "PostToolUseFailure", "postToolUse", "postToolUseFailure"].includes(phase)) {
    if (info.size > 24576) return;
    // These are point observations unless the host supplies a duration.
    const duration = Number.isSafeInteger(e.duration) && e.duration > 0 ? e.duration : 0;
    const op = {tool:category(e.tool_name), result:e.failure_type === "permission_denied" ? "unknown" :
        phase.endsWith("Failure") || e.tool_output?.isError === true ? "error" : "ok",
      started_ms:now-duration, ended_ms:now};
    appendFileSync(file, JSON.stringify(op)+"\n", {flag:"a"});
    return;
  }
  // A session may close long after a turn was abandoned.
  if (phase === "SessionEnd") { unlinkSync(file); return; }
  if (!["Stop","StopFailure","Interrupt","stop"].includes(phase)) return;
  const finished = join(root, randomUUID());
  renameSync(file, finished);
  let lines;
  try { lines = readFileSync(finished,"utf8").trim().split("\n"); }
  finally { unlinkSync(finished); }
  const turn = JSON.parse(lines[0]);
  if (turn.provider !== provider || now <= turn.started_ms || now - turn.started_ms > 86400000) return;
  // Rebuild only the allowed fields. Never upload the hook payload or raw file.
  const tools = [];
  for (const line of lines.slice(1, 100)) {
    const op = JSON.parse(line);
    tools.push({tool:op.tool,result:op.result,started_ms:Math.max(turn.started_ms, op.started_ms),ended_ms:op.ended_ms});
  }
  const status = phase === "StopFailure" || e.status === "error" ? "failed" :
    phase === "Interrupt" || e.status === "aborted" ? "interrupted" : "completed";
  if (!await submit({provider,run_id:turn.run_id,started_ms:turn.started_ms,ended_ms:now,status,tools}))
    console.error("Tandem could not send this turn. Check the cloud key and network access.");
}

main().catch(error => {
  if (error.code !== "ENOENT") console.error("Tandem could not record this turn.");
}).finally(() => {
  if (provider === "cursor-cloud") console.log(JSON.stringify(beforeSubmit ? {continue:true} : {}));
});
