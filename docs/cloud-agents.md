# Cloud agents, project plugins, ACP and MCP

These connections record **machine time only**. A hosted agent can run for an hour while you are away and add zero seconds to your counted time. Overlapping agents share one clock. The private [delegated estimate](productive-struggle.md#human--delegated-work) also requires local evidence of your work.

Use the recorder, API and dashboard from the same revision. The server needs migrations through `0045_agent_keys.sql`. A normal `tandem setup` does not edit repositories or connect a cloud account.

## Amp, Claude Code, Copilot and Cursor

1. Open **Projects → your project → Manage → Cloud agents**. Choose the provider that runs the agent.
2. At the root of the matching Git checkout, run the command in the table. Review and commit the generated files so the cloud checkout can load them. Approve the project hooks or plugin in the host if prompted.
3. Select **Create cloud key**. Save `TANDEM_AGENT_KEY` as a secret and `TANDEM_AGENT_URL` as the exact endpoint shown. Use the provider's environment for that project and owner only. Select **Hide key** when done.
4. Allow outbound HTTPS to your Tandem server. The command hooks need Node.js 22 or newer on PATH and a private, writable temporary directory. The Amp plugin uses Amp's runtime. No Tandem daemon or package install is needed in the checkout.
5. Start a new task and let it finish. Check **Settings → Computers** for the last receipt, then **Agents** for runtime after the next count. The report is sent when the host closes the turn.

| Host | Command | Files and provider settings |
| --- | --- | --- |
| Claude Code on the web | `tandem cloud claude` | Loads [project hooks](https://code.claude.com/docs/en/hooks) from `.claude/settings.json` and runs `.claude/tandem-cloud.mjs` only when `CLAUDE_CODE_REMOTE=true` and a key is available. Configure a dedicated [cloud environment](https://code.claude.com/docs/en/claude-code-on-the-web). |
| Amp Orb | `tandem cloud amp` | Loads the [project plugin](https://ampcode.com/docs/customize/plugins) at `.amp/plugins/tandem-cloud.ts`. Use [project secrets](https://ampcode.com/docs/orbs/handling-secrets) in an orb that loads project plugins. Only a confirmed root thread with matching start and end message IDs reports. |
| GitHub Copilot cloud agent | `tandem cloud copilot` | Uses [GitHub hooks](https://docs.github.com/en/copilot/reference/hooks-reference) in `.github/hooks/tandem.json` and the adjacent script. Add both values as repository [Agents secrets](https://docs.github.com/en/copilot/how-tos/copilot-on-github/customize-copilot/customize-cloud-agent/configure-secrets-and-variables) so they also reach cloud sandboxes. Use a repository where only your tasks have access. |
| Cursor Cloud | `tandem cloud cursor` | Loads `.cursor/hooks.json` and `.cursor/tandem-cloud.mjs`. Set the two values in the cloud agent environment. [Project hooks](https://cursor.com/docs/hooks) can miss early read-only turns. |

**Keep the key out of Git and your local shell profile.** Processes in a hosted environment can use its secrets. Anyone with this key can submit machine activity for this one project and provider. It cannot read your account, select a different project or submit human events. Avoid a shared environment where someone else's runs could be attached to your account.

To disconnect, revoke the cloud key in **Settings → Computers**, remove both environment entries, and run the same command with `--remove`. Review and commit the removal. The command preserves unrelated hooks and refuses to replace a customized script. To rotate a key, create a replacement for the same provider, update the environment and revoke the old key.

## Capy and Pi Durable

**Capy** uses one [plugin](https://docs.capy.ai/plugins/hooks) for paired devices and cloud environments. In the Git root, run `tandem connect capy` (also available as `tandem cloud capy`). In a Capy thread, ask Capy to validate and save `.capy/tandem` with `plugin_save`. Review the requested permissions and approve it for the project. Approve each paired device in Capy. A paired device needs a configured `tandem` executable on its PATH. A cloud machine needs Bash, Node.js, network access and the **Capy Cloud** project key and endpoint described above. Keep the secret in the cloud environment. A matching root thread's prompt and stop produce one machine interval. Disable the saved plugin in Capy, revoke any cloud key, and run `tandem disconnect capy` to remove the generated copy.

**Pi Durable** is a library embedded in an application. In its Git root, run `tandem connect pi-durable`. In the host's [extension registry](https://github.com/earendil-works/pi/tree/main/packages/durable) setup, import the generated module relative to the entry point and install it once before starting the runtime.

```js
import { Tandem } from "./.tandem/pi-durable.mjs";
registry.install(Tandem);
```

The host needs a local `tandem` executable on PATH or an absolute `TANDEM_BIN` path. Each model request and response pair uses the agent's checkout and provider session. A queued message adds no time. Remove the import and registration before running `tandem disconnect pi-durable`.

## Managed Codex Cloud

[OpenAI's cloud hook requirements](https://learn.chatgpt.com/docs/hooks#hooks-with-cloud-orchestration) limit this connection to managed workspaces with remote hooks enabled, on Work Cloud with local computer access or dots. Personal accounts and Work Cloud without local computer access cannot use it. Local Codex uses the ordinary recorder hooks.

An administrator needs a dedicated MCP connection for one owner and checkout. A workspace-wide shared credential would attribute everybody's runs to one project. If you cannot isolate access and the working directory, leave this integration off.

1. Create a **Codex Cloud (managed)** key for the project. In the service environment, set the two values above, `TANDEM_CHECKOUT` to the exact absolute checkout directory reported by Codex, and `TANDEM_HOOK_TOKEN` to a separate random bearer secret of at least 32 characters. Keep the agent key on the service.
2. In [apps/cloud](../apps/cloud), use Node.js 22.12+ and run `pnpm install --frozen-lockfile --ignore-scripts`, then `pnpm start`. The service listens on loopback port 8787 by default. Set `PORT` to override it. Use a single instance because it keeps open turns in memory.
3. Expose only `/mcp` through a trusted HTTPS proxy. Forward the Authorization header and use the loopback host header upstream. Disable request body and credential logging. Configure an authenticated Streamable HTTP MCP connection named `tandem` with `Authorization: Bearer <TANDEM_HOOK_TOKEN>`. Restrict access to that owner. Browser origins are rejected.
4. In Agent Security, apply the [global MCP hook definitions](../apps/cloud/codex-hooks.json) for that connection. Preserve the input filters. They send IDs and the working directory for matching, plus tool names and call IDs on tool events. The service returns an empty decision and sends a separate sanitized report to Tandem on stop or interruption.
5. Verify a task in the configured checkout. A task with another working directory is ignored. Disable the rules and connection before shutting the service down and revoking its project key.

## Local agents using ACP

For a local editor that launches a separate [Agent Client Protocol](https://agentclientprotocol.com/) process over standard input and output, first register the checkout with `tandem add /absolute/path/to/project`. In the editor's agent settings, change the executable to `tandem` and put `acp`, `--`, and the original executable ahead of its original arguments. For example, an existing command of `my-agent --acp` becomes `tandem acp -- my-agent --acp`. Use the executable your editor already runs. Restore the original command to disconnect.

Use one connection per agent. Prefer its native plugin when available. The relay skips a directly named agent with an installed Tandem integration, but cannot identify a second integration hidden behind a launcher. It forwards original bytes, preserves the child exit code and only observes sessions in registered checkouts. Multi-directory sessions are skipped. ACP v1 measures the prompt through its final response, which can include waits. Experimental v2 measures running intervals and excludes time waiting for input. A missing final boundary, a pause, or a changed binding discards unconfirmed time. Reopen the agent connection after resuming.

## MCP tools in a local chat

For a stdio [MCP tool server](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) dedicated to one registered checkout, replace its launch command with `tandem mcp --project /absolute/path/to/project -- original-server original-arguments`. Use the original program and arguments. Restore them to disconnect. Leave this off for a shared server whose calls could come from several projects.

The relay forwards the original stream. It matches `tools/call` requests and, for clients advertising [sampling](https://modelcontextprotocol.io/specification/2025-11-25/client/sampling), server-initiated `sampling/createMessage` requests by direction and ID. An interval can include a wait for approval. Ordinary chat messages, idle gaps, resources and prompts have no inferred duration. This does not cover a remote HTTP MCP server.

## What a report means

Tandem accepts a provider, a random run ID, start and end times, status and up to 99 tool categories with timing and outcomes. A post-tool event without a duration represents a single instant. Missing hooks, abandoned turns, older host versions, or blocked network access can leave gaps. Command hooks keep temporary timing records in the host environment. Delivery retries once after a connection or server error with the same receipt. An HTTP rejection, including a rate limit, ends delivery for that turn. There is no offline queue in the hosted agent. The server rejects a changed receipt and intervals over 24 hours.

The local tests use generated scripts with simulated host events, the official MCP and ACP SDKs, and a PostgreSQL test database. They do not establish that every hosted environment enables hooks, loads project plugins, or permits network access.
