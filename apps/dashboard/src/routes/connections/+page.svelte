<!-- SPDX-License-Identifier: AGPL-3.0-only
     Connections: the computers and editor keys that report to this account, what each one said, and how to add one. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { deviceState } from '#lib/devices.ts';
  import { monthDay, sourceName, when } from '#lib/format.ts';
  import { sourceLines, statusBadge } from '#lib/integrations.ts';
  import { keys } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const client = useQueryClient();
  const devices = createQuery(() => ({ queryKey: keys.devices, queryFn: () => unwrap(api.GET('/api/v1/devices')) }));
  const health = createQuery(() => ({ queryKey: keys.integrations, queryFn: () => unwrap(api.GET('/api/v1/integrations')) }));
  const reports = $derived(new Map((health.data ?? []).map((d) => [d.id, d])));

  // A computer going quiet changes no data, so the clock is its own input.
  let now = $state(Date.now());
  $effect(() => {
    const tick = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(tick);
  });

  const kind = (device: Schemas['Device']) => {
    if (device.platform === 'wakatime') return 'Editor key';
    const os = reports.get(device.id)?.os;
    return os ? `${os} computer` : device.platform || 'Computer';
  };
  const version = (id: string) =>
    reports.get(id)?.sources.find((s) => s.source_id === 'recorder')?.capability_report?.source_version;

  let editorLabel = $state('My editors');
  const editorKey = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/wakatime-keys', { body: { label: editorLabel } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.devices }),
  }));
  const config = $derived(
    editorKey.data ? `[settings]\napi_url = ${editorKey.data.api_url}\napi_key = ${editorKey.data.api_key}\n` : '',
  );

  let deviceLabel = $state('Laptop');
  const pairing = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/pairing-codes', { body: { label: deviceLabel } })),
  }));

  let removing = $state<Schemas['Device'] | null>(null);
  const revoke = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.DELETE('/api/v1/devices/{id}', { params: { path: { id } } })),
    onSuccess: () => {
      removing = null;
      client.invalidateQueries({ queryKey: keys.devices });
      client.invalidateQueries({ queryKey: keys.integrations });
      toast('Device removed. Its key stops working now.');
    },
  }));
</script>

<svelte:head><title>Connections · Tandem</title></svelte:head>

<main class="page" id="main" tabindex="-1">
  <div class="title-row">
    <h1>Connections</h1>
    <a class="pill pill--primary" href="/setup">Add this computer</a>
  </div>
  <Problem error={devices.error ?? health.error} retry={() => (devices.refetch(), health.refetch())} />

  <section class="card panel" aria-labelledby="devices-title">
    <h2 id="devices-title">Computers and keys</h2>
    <p>What each one last sent. Tandem only knows what has arrived, so a quiet computer may be off, offline or simply idle.</p>
    {#if devices.data}
      <ul class="rows">
        {#each devices.data as device (device.id)}
          {@const report = reports.get(device.id)}
          {@const state = health.data ? deviceState(report, now) : null}
          <li class="device">
            <span class="device-head">
              <span>
                <b>{device.label}</b>
                <small>{kind(device)}{version(device.id) ? ` · recorder ${version(device.id)}` : ''} · added {monthDay.format(new Date(device.created_at))} · last sent {when(device.last_seen_at)}</small>
              </span>
              <span class="actions">
                {#if state}<span class="badge {state.tone}">{state.label}</span>{/if}
                <button type="button" class="pill pill--small pill--danger" aria-label="Remove {device.label}" onclick={() => (removing = device)}>Remove</button>
              </span>
            </span>
            {#if report?.sources.length}
              <details>
                <summary>What reports from here ({report.sources.length})</summary>
                <ul class="rows">
                  {#each report.sources as source (source.source_id)}
                    {@const badge = statusBadge(source.status)}
                    <li>
                      <span><b>{sourceName(source.source_id)}</b>{#each sourceLines(source) as line, i (i)}<small>{line}</small>{/each}<small>Last reported {when(source.last_reported_at)}</small></span>
                      <span class="badge {badge.tone}">{badge.label}</span>
                    </li>
                  {/each}
                </ul>
              </details>
            {/if}
          </li>
        {:else}
          <li><span>No computers or keys yet. Add this computer, or connect an editor below.</span></li>
        {/each}
      </ul>
    {:else if !devices.error}
      <Skeleton height="6rem" />
    {/if}
  </section>

  <section class="card panel" aria-labelledby="editors-title">
    <h2 id="editors-title">Use a WakaTime editor plugin</h2>
    <p>Any editor with a WakaTime plugin can report to Tandem, set up the way Hackatime is. Only project names, languages and times are kept; file paths and branches are dropped before storing.</p>
    <form class="inline-form" onsubmit={(event) => (event.preventDefault(), editorKey.mutate())}>
      <label class="field">Key name<input class="input" bind:value={editorLabel} required maxlength="80" /></label>
      <button class="pill" type="submit" disabled={editorKey.isPending}>Create key</button>
    </form>
    <Problem error={editorKey.error} />
    {#if config}
      <ol class="list-decimal space-y-2 pl-5">
        <li>Save this as <span class="code">~/.wakatime.cfg</span>. It replaces any Hackatime or WakaTime settings there, so keep a copy if you use them.
          <div class="mt-2"><Copy label="editor settings" text={config} /></div></li>
        <li>Install the WakaTime plugin in your editor and restart it.</li>
        <li>Work for a few minutes. Your project appears on <a href="/">Overview</a>.</li>
      </ol>
      <p class="notice">This key is shown once. Create a new one if you lose it.</p>
    {/if}
  </section>

  <section class="card panel" aria-labelledby="headless-title">
    <h2 id="headless-title">A computer without a browser</h2>
    <p>For one you reach over SSH: install the recorder there, make a pairing code here and run the command it shows.</p>
    <form class="inline-form" onsubmit={(event) => (event.preventDefault(), pairing.mutate())}>
      <label class="field">Device name<input class="input" bind:value={deviceLabel} required maxlength="80" /></label>
      <button class="pill" type="submit" disabled={pairing.isPending}>Get pairing code</button>
    </form>
    <Problem error={pairing.error} />
    {#if pairing.data}
      <Copy label="pairing command" text={`tandem pair ${pairing.data.code} --server ${location.origin}`} />
      <p>Run this on that computer. The code works once, within 10 minutes. Other clients can exchange it at <span class="code">POST /api/v1/devices/register</span>.</p>
    {/if}
  </section>
</main>

<Dialog bind:open={() => removing !== null, (open) => !open && (removing = null)} title="Remove {removing?.label}?" description="Its key stops working at once. Time it already sent stays.">
  <Problem error={revoke.error} />
  <div class="actions">
    <button type="button" class="pill" onclick={() => (removing = null)}>Keep it</button>
    <button type="button" class="pill pill--danger" disabled={revoke.isPending} onclick={() => removing && revoke.mutate(removing.id)}>Remove</button>
  </div>
</Dialog>

<style>
  .rows > li.device { grid-template-columns: minmax(0, 1fr); gap: 0.25rem; }
  .device-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 0.6rem; }
  .device-head > span:first-child { display: grid; min-width: 0; overflow-wrap: anywhere; }
  summary { cursor: pointer; min-height: 32px; font-weight: 600; }
</style>
