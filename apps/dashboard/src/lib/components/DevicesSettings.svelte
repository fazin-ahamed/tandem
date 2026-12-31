<!-- SPDX-License-Identifier: AGPL-3.0-only
     Settings › Computers: whether anything is reporting right now, each computer and editor key with what it
     detected, and one place to add another. Read again every 15 seconds while open, so a first heartbeat shows itself. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { material } from '#lib/agents.ts';
  import { deviceState } from '#lib/devices.ts';
  import { sourceName, when } from '#lib/format.ts';
  import { sourceLines } from '#lib/integrations.ts';
  import { keys } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';
  import AgentMark from './AgentMark.svelte';
  import Icon from './Icon.svelte';
  import PairArt from './PairArt.svelte';

  const LIVE_MS = 10 * 60_000;
  const client = useQueryClient();
  const devices = createQuery(() => ({ queryKey: keys.devices, queryFn: () => unwrap(api.GET('/api/v1/devices')), refetchInterval: 15_000 }));
  const health = createQuery(() => ({ queryKey: keys.integrations, queryFn: () => unwrap(api.GET('/api/v1/integrations')), refetchInterval: 15_000 }));
  const reports = $derived(new Map((health.data ?? []).map((d) => [d.id, d])));

  // A computer going quiet changes no data, so the clock is its own input.
  let now = $state(Date.now());
  $effect(() => {
    const tick = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(tick);
  });

  // A remote turn can arrive while every local recorder is offline.
  const latest = $derived.by(() => {
    let best: { at: number; device: string; source: string } | null = null;
    for (const d of health.data ?? []) {
      if (d.kind === 'agent_key') continue;
      for (const s of d.sources) {
        const at = Date.parse(s.last_reported_at);
        if (!best || at > best.at) best = { at, device: d.label, source: s.source_id };
      }
    }
    return best;
  });
  const tracking = $derived(
    !devices.data || !health.data ? 'loading' : !devices.data.length ? 'none'
      : devices.data.every((d) => reports.get(d.id)?.kind === 'agent_key') ? 'cloud'
      : !latest ? 'waiting' : now - latest.at < LIVE_MS ? 'live' : 'quiet',
  );
  // Minutes are what matter while checking that tracking works.
  const ago = (at: number) => {
    const minutes = Math.round((now - at) / 60_000);
    return minutes < 1 ? 'just now' : minutes < 60 ? `${minutes} min ago` : when(new Date(at).toISOString());
  };

  const kind = (device: Schemas['Device']) => {
    if (device.platform === 'wakatime') return 'Editor key';
    if (reports.get(device.id)?.kind === 'agent_key') return 'Cloud agent key';
    const os = reports.get(device.id)?.os;
    return os ? `${os} computer` : device.platform || 'Computer';
  };
  const version = (id: string) => reports.get(id)?.sources.find((s) => s.source_id === 'recorder')?.capability_report?.source_version;

  let way = $state<'computer' | 'editor' | 'ssh'>('computer');

  let editorLabel = $state('My editors');
  const editorKey = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/wakatime-keys', { body: { label: editorLabel } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.devices }),
  }));
  const config = $derived(editorKey.data ? `[settings]\napi_url = ${editorKey.data.api_url}\napi_key = ${editorKey.data.api_key}\n` : '');
  // The new key's first heartbeat, spotted by the regular read.
  const heard = $derived(editorKey.data ? devices.data?.find((d) => d.id === editorKey.data?.device_id)?.last_seen_at : null);

  let deviceLabel = $state('Server');
  const pairing = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/pairing-codes', { body: { label: deviceLabel } })),
  }));

  let removing = $state<Schemas['Device'] | null>(null);
  const revoke = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.DELETE('/api/v1/devices/{id}', { params: { path: { id } } })),
    onSuccess: (_, id) => {
      if (editorKey.data?.device_id === id) editorKey.reset();
      removing = null;
      client.invalidateQueries({ queryKey: keys.devices });
      client.invalidateQueries({ queryKey: keys.integrations });
      toast('Removed. Its key stops working now.');
    },
  }));
</script>

<section class="track" data-state={tracking} aria-live="polite">
  <div class="track-main">
    {#if tracking === 'loading'}
      <h2><span class="track-light" aria-hidden="true"></span>Checking</h2>
    {:else if tracking === 'live'}
      <h2><span class="track-light" aria-hidden="true"></span>Tracking</h2>
      <p>Last heartbeat {ago(latest!.at)} from {latest!.device}, via {sourceName(latest!.source)}.</p>
    {:else if tracking === 'quiet'}
      <h2><span class="track-light" aria-hidden="true"></span>Quiet</h2>
      <p>Last heartbeat {ago(latest!.at)} from {latest!.device}. Start working and this turns green within a minute. Still quiet? Run <span class="code">tandem doctor</span> on that computer.</p>
    {:else if tracking === 'cloud'}
      <h2><span class="track-light" aria-hidden="true"></span>Cloud agents only</h2>
      <p>Cloud keys report agent runtime. Add a computer to record your own work.</p>
    {:else if tracking === 'waiting'}
      <h2><span class="track-light" aria-hidden="true"></span>Waiting for the first heartbeat</h2>
      <p>Something is paired but hasn’t sent anything yet. Open a project and type for a minute, or run <span class="code">tandem doctor</span>.</p>
    {:else}
      <h2><span class="track-light" aria-hidden="true"></span>Not connected yet</h2>
      <p>Add this computer and Tandem starts counting a minute after you begin.</p>
    {/if}
    {#if tracking === 'none' || tracking === 'cloud'}<a class="pill pill--primary" href="/setup">Add this computer</a>{/if}
  </div>
  <PairArt asleep={tracking !== 'live'} />
</section>

<Problem error={devices.error ?? health.error} retry={() => (devices.refetch(), health.refetch())} />

<section class="set" aria-labelledby="devices-title">
  <div>
    <h2 id="devices-title">Devices and tools</h2>
    {#if devices.data?.length}<p>{devices.data.length} connected</p>{/if}
  </div>
  {#if devices.data}
    <ul>
      {#each devices.data as device (device.id)}
        {@const report = reports.get(device.id)}
        {@const status = health.data ? deviceState(report, now) : null}
        {@const notes = (report?.sources ?? []).filter((s) => s.status === 'problem').flatMap((s) => sourceLines(s).map((line) => `${sourceName(s.source_id)}: ${line}`))}
        <li class="device-row">
          <span class="device-icon"><Icon name={device.platform === 'wakatime' || report?.kind === 'agent_key' ? 'key' : 'laptop'} /></span>
          <div class="device-main">
            <p class="device-name"><strong>{device.label}</strong>{#if status}<span class="badge {status.tone}">{status.label}</span>{/if}</p>
            <p class="rule">{kind(device)}{version(device.id) ? `, recorder ${version(device.id)}` : ''}, last sent {when(device.last_seen_at)}</p>
            {#if device.platform !== 'wakatime' && version(device.id) === '0.1.0'}
              <p class="device-note"><a href="/setup">Update this recorder</a> once to receive automatic updates.</p>
            {/if}
            {#if report?.sources.length}
              <ul class="tool-list">
                {#each report.sources.filter((s) => s.source_id !== 'recorder') as source (source.source_id)}
                  <li class:is-warn={source.status === 'problem'}><span class="logo-tile" aria-hidden="true"><AgentMark material={material(source.source_id)} name={sourceName(source.source_id)} /></span>{sourceName(source.source_id)}</li>
                {/each}
              </ul>
            {/if}
            {#each notes as note (note)}<p class="device-note">{note}</p>{/each}
          </div>
          <button type="button" class="device-remove" aria-label="Remove {device.label}" onclick={() => (removing = device)}>Remove</button>
        </li>
      {:else}
        <li class="device-row device-row--empty"><span class="rule">Nothing yet. Add this computer below, or connect an editor.</span></li>
      {/each}
    </ul>
  {:else if !devices.error}
    <div class="devices-loading"><Skeleton height="5rem" /></div>
  {/if}
</section>

<section class="set add-way" aria-labelledby="add-title">
  <div><h2 id="add-title">Add a connection</h2></div>
  <div>
  <div class="segmented" role="tablist" aria-label="How to connect">
    <button type="button" role="tab" aria-selected={way === 'computer'} onclick={() => (way = 'computer')}><Icon name="laptop" size={16} />This computer</button>
    <button type="button" role="tab" aria-selected={way === 'editor'} onclick={() => (way = 'editor')}><Icon name="key" size={16} />Editor plugin</button>
    <button type="button" role="tab" aria-selected={way === 'ssh'} onclick={() => (way = 'ssh')}><Icon name="terminal" size={16} />Over SSH</button>
  </div>

  {#if way === 'computer'}
    <p>The recorder sees your editors, terminals and agents, signs in through your browser and starts at login.</p>
    <p><a class="pill pill--primary" href="/setup">Set up this computer</a></p>
  {:else if way === 'editor'}
    <p>Any editor with a WakaTime plugin can report here. Only project names, languages and times are kept.</p>
    {#if !config}
      <form class="inline-form" onsubmit={(event) => (event.preventDefault(), editorKey.mutate())}>
        <label class="field">Key name<input class="input" bind:value={editorLabel} required maxlength="80" /></label>
        <button class="pill" type="submit" disabled={editorKey.isPending}>Create key</button>
      </form>
      <Problem error={editorKey.error} />
    {:else}
      <ol class="steps-list">
        <li>Save this as <span class="code">~/.wakatime.cfg</span>. It replaces any Hackatime or WakaTime settings there.<Copy label="editor settings" text={config} /></li>
        <li>Install the WakaTime plugin in your editor and restart it.</li>
        <li>Type in any project for a minute.</li>
      </ol>
      <p class="heartbeat" data-heard={heard ? 'yes' : 'no'} aria-live="polite">
        <span class="track-light" aria-hidden="true"></span>
        {heard ? 'Got it. Your editor is reporting.' : 'Waiting for the first heartbeat'}
      </p>
      <p class="rule">Save this key before continuing. Creating another key leaves this one active until you remove it.</p>
      <button type="button" class="pill" onclick={() => { editorKey.reset(); editorLabel = ''; }}>Set up another key</button>
    {/if}
  {:else}
    <p>For a computer with no browser: install the recorder there, make a code here and run what it shows.</p>
    <form class="inline-form" onsubmit={(event) => (event.preventDefault(), pairing.mutate())}>
      <label class="field">Computer name<input class="input" bind:value={deviceLabel} required maxlength="80" /></label>
      <button class="pill" type="submit" disabled={pairing.isPending}>Get pairing code</button>
    </form>
    <Problem error={pairing.error} />
    {#if pairing.data}
      <Copy label="pairing command" text={`tandem pair ${pairing.data.code} --server ${location.origin}`} />
      <p class="rule">Works once, within 10 minutes.</p>
    {/if}
  {/if}
  </div>
</section>

<Dialog bind:open={() => removing !== null, (open) => !open && (removing = null)} title="Remove {removing?.label}?" description="Its key stops working at once. Time it already sent stays.">
  <Problem error={revoke.error} />
  <div class="actions">
    <button type="button" class="pill" onclick={() => (removing = null)}>Keep it</button>
    <button type="button" class="pill pill--danger" disabled={revoke.isPending} onclick={() => removing && revoke.mutate(removing.id)}>Remove</button>
  </div>
</Dialog>
