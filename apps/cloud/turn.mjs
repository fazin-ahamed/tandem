// Managed by Tandem cloud. SPDX-License-Identifier: AGPL-3.0-only
// The recorder embeds these helpers into each standalone cloud hook.
import { randomUUID, createHash } from "node:crypto";

export function category(name) {
  switch (name) {
    case "shell_command": case "Bash": case "Shell": case "bash": case "powershell": case "shell": return "shell";
    case "edit_file": case "create_file": case "Write": case "Edit": case "edit": case "create": case "apply_patch": return "edit";
    case "Read": case "read_file": case "view": return "read";
    case "Grep": case "Glob": case "grep": case "glob": return "search";
    default: return "other";
  }
}

export function begin(provider) {
  return { provider, run_id: randomUUID(), started_ms: Date.now(), tools: [] };
}

export async function submit(turn) {
  const key = process.env.TANDEM_AGENT_KEY;
  const endpoint = URL.parse(process.env.TANDEM_AGENT_URL);
  if (!endpoint || !key?.startsWith("tdm_") || endpoint.username || endpoint.password ||
      endpoint.pathname !== "/api/v1/agent-runs" || endpoint.search || endpoint.hash ||
      (endpoint.protocol !== "https:" && !(endpoint.protocol === "http:" && endpoint.hostname === "127.0.0.1"))) return false;
  const body = JSON.stringify(turn);
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const response = await fetch(endpoint, {method:"POST", body, redirect:"error",
        headers: {authorization:"Bearer " + key,"content-type":"application/json"},
        signal: AbortSignal.timeout(1500)});
      await response.body?.cancel();
      if (response.status === 202) return true;
      if (response.status < 500) return false;
    } catch { /* Retry the identical receipt once after a connection error. */ }
  }
  return false;
}
