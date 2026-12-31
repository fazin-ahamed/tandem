<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { keys } from '#lib/queries.ts';
  import { sourceName } from '#lib/format.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Problem from '#lib/ui/Problem.svelte';

  let { project }: { project: string } = $props();
  const client = useQueryClient();
  const hosts = ['claude-cloud', 'amp-orb', 'capy-cloud', 'cursor-cloud', 'copilot-cloud', 'codex-cloud'] as const;
  let provider = $state<Schemas['AgentKeyRequest']['provider']>('claude-cloud');
  const managed = $derived(provider === 'codex-cloud');
  const key = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/agent-keys', { body: { project_id: project, provider } })),
    onSuccess: () => Promise.all([
      client.invalidateQueries({ queryKey: keys.devices }),
      client.invalidateQueries({ queryKey: keys.integrations }),
    ]),
    gcTime: 0,
  }));
</script>

<section class="card panel" aria-labelledby="cloud-agents">
  <h2 id="cloud-agents">Cloud agents</h2>
  <p>Record agent runtime for this project. Cloud keys can’t read your account or report human time.</p>
  <label class="field">Provider
    <select class="input" bind:value={provider} disabled={key.isPending || !!key.data}>
      {#each hosts as host}
        <option value={host}>{sourceName(host)}</option>
      {/each}
    </select>
  </label>
  {#if managed}
    <p>Requires a managed workspace with global MCP hooks and a dedicated Tandem hook service. Personal Codex Cloud accounts don’t support these hooks.</p>
  {:else if provider === 'capy-cloud'}
    <p>Run this at the repository root. Save the generated .capy/tandem folder through Capy’s plugin_save and approve it for this project. Use a private cloud environment.</p>
    <Copy label="cloud setup command" text="tandem cloud capy" />
  {:else}
    <p>Run this in the repository root, then review and commit the generated files. Use an environment dedicated to your tasks. Anyone with its key can report agent activity under your name.</p>
    <Copy label="cloud setup command" text={'tandem cloud ' + provider.split('-')[0]} />
  {/if}
  <p><a href="https://github.com/fazin-ahamed/tandem/blob/main/docs/cloud-agents.md" target="_blank" rel="noreferrer">Setup and network requirements</a></p>
  {#if key.data}
    <p>Save these in the {managed ? 'hook service' : 'cloud environment'} settings. Keep the key out of your repository. It won’t be shown again.</p>
    <Copy label="cloud environment variables" text={`TANDEM_AGENT_URL=${key.data.api_url}\nTANDEM_AGENT_KEY=${key.data.api_key}`} />
    <button type="button" class="pill" onclick={() => key.reset()}>Hide key</button>
  {:else}
    <button type="button" class="pill" disabled={key.isPending} onclick={() => key.mutate()}>Create cloud key</button>
  {/if}
  <Problem error={key.error} />
  <p class="rule">Check reports or remove the key in <a href="/settings?section=devices">Settings → Computers</a>.</p>
</section>
