<!-- SPDX-License-Identifier: AGPL-3.0-only
     Add this computer: pick the system, install, approve in the browser, and watch that computer’s
     first activity arrive. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import { route, signUpFirst } from '#lib/onboard.ts';
  import { keys, me as meQuery } from '#lib/queries.ts';
  import { attempt, detect, download, editorCommand, HOSTED, releasePage, RELEASE, systems, type System } from '#lib/setup.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Problem from '#lib/ui/Problem.svelte';

  const client = useQueryClient();
  const who = createQuery(meQuery);
  let system = $state<System>(detect(navigator.userAgent));

  // Which computers existed when this attempt began. Kept for the tab, so a reload doesn't lose the attempt.
  const KNOWN = 'tandem.setup.known';
  function remembered(): Set<string> | undefined {
    try {
      const raw = sessionStorage.getItem(KNOWN);
      return raw ? new Set<string>(JSON.parse(raw)) : undefined;
    } catch {
      return undefined;
    }
  }
  let known = $state(remembered());
  let connected = $state(false);

  // Watch for the new computer while this page is open, and stop once it has reported.
  const devices = createQuery(() => ({
    queryKey: keys.devices,
    queryFn: () => unwrap(api.GET('/api/v1/devices')),
    refetchInterval: connected ? false : 4000,
    staleTime: 0,
  }));
  const health = createQuery(() => ({
    queryKey: keys.integrations,
    queryFn: () => unwrap(api.GET('/api/v1/integrations')),
    refetchInterval: connected ? false : 4000,
    staleTime: 0,
  }));
  const progress = $derived(attempt(known, devices.data, health.data));

  $effect(() => {
    // Only a fresh answer may start an attempt: a cached list would make a computer added since look new.
    if (known || !devices.data || !devices.isFetchedAfterMount) return;
    known = new Set(devices.data.map((d) => d.id));
    try {
      sessionStorage.setItem(KNOWN, JSON.stringify([...known]));
    } catch {
      // A private window may refuse. The attempt then lasts until the page closes.
    }
  });
  $effect(() => {
    if (progress.state !== 'active') return;
    connected = true;
    try {
      sessionStorage.removeItem(KNOWN);
    } catch {
      // Nothing was stored.
    }
  });

  let label = $state('My editors');
  const editorKey = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/wakatime-keys', { body: { label } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.devices }),
  }));
</script>

<svelte:head><title>Add this computer · Tandem</title></svelte:head>

{#snippet details()}
  <div class="range-tabs" role="group" aria-label="Your system">
    {#each systems as option (option.id)}
      <button type="button" class="range-tab" aria-pressed={system === option.id} onclick={() => (system = option.id)}>{option.label}</button>
    {/each}
  </div>

  <ol class="steps">
    <li>
      <span class="step-link chain" aria-hidden="true"><i class="time-plain" style:--part="100%"></i></span>
      <span class="step-number" aria-hidden="true">1</span>
      <h2>Install the recorder</h2>
      {#if !HOSTED.includes(location.origin)}
        <p>Extract the archive for your computer and run <span class="code">{system === 'windows' ? '.\\tandem.exe' : './tandem'} setup --server {location.origin}</span> from that folder to pair with this server.</p>
        <a href={releasePage}>Download an archive</a>
      {:else if system === 'linux'}
        <p>Extract both programs into one folder. Run <span class="code">./tandem setup</span> there.</p>
        <div class="actions" style="justify-content: flex-start">
          <a class="pill pill--primary" href={download('tandem-recorder-x86_64-unknown-linux-gnu.tar.gz')}>Linux x64</a>
          <a class="pill" href={download('tandem-recorder-aarch64-unknown-linux-gnu.tar.gz')}>Linux ARM64</a>
        </div>
      {:else if system === 'windows'}
        <p>Run the installer and choose to connect your tools. You can also open Tandem Setup from the Start menu.</p>
        <a class="pill pill--primary" href={download('tandem-recorder-x86_64-pc-windows-msvc-setup.exe')}>Download Windows x64 (.exe)</a>
        <p><a href={download('tandem-recorder-x86_64-pc-windows-msvc.zip')}>Download the ZIP instead</a></p>
        <p class="notice">This beta is unsigned. Windows may show a warning.</p>
      {:else}
        <p>Download the disk image for your Mac, open it and double-click <span class="code">Tandem</span>.</p>
        <div class="actions" style="justify-content: flex-start">
          <a class="pill pill--primary" href={download('tandem-recorder-aarch64-apple-darwin.dmg')}>Apple silicon (.dmg)</a>
          <a class="pill" href={download('tandem-recorder-x86_64-apple-darwin.dmg')}>Intel (.dmg)</a>
        </div>
        <p class="notice">This beta isn’t notarized. macOS may show a warning.</p>
      {/if}
      <p>Already installed beta.11 or earlier? Quit the tray and run setup once more. Your pairing and queued activity stay on this computer.</p>
      <p class="text-muted">Hosted recorders check daily for signed updates. Run <span class="code">tandem auto-update off</span> to opt out.</p>
      <p class="text-muted">Version {RELEASE}. <a href={releasePage} rel="noreferrer">Checksums and other downloads</a></p>
    </li>
    <li>
      <span class="step-link chain" aria-hidden="true"><i class="time-plain" style:--part="100%"></i></span>
      <span class="step-number" aria-hidden="true">2</span>
      <h2>Approve it in your browser</h2>
      <p>Setup opens this site in your browser. Check the name and choose <strong>Approve</strong>.</p>
      <p>It also connects the editors and coding agents it finds. It lists every change and asks first{system === 'mac' ? ', in a dialog when opened from the disk image' : ''}. Tools you install later are connected within minutes unless you say no. Running <span class="code">tandem uninstall</span> removes them.</p>
    </li>
    <li>
      <span class="step-link chain" aria-hidden="true"><i class="time-plain" style:--part="100%"></i></span>
      <span class="step-number" aria-hidden="true">3</span>
      <h2>Work as usual</h2>
      <p>There’s no timer to start. Open a project in your editor or run your agent. Check what’s connected any time with <span class="code">tandem doctor</span>.</p>
    </li>
  </ol>

  <details class="card panel editor-only">
    <summary>Only want editor time?</summary>
    <p>Skip the recorder and use any WakaTime plugin, the way Hackatime works. Make a key, paste one command, restart your editor.</p>
    <form
      class="inline-form"
      onsubmit={(event) => {
        event.preventDefault();
        editorKey.mutate();
      }}
    >
      <label class="field">Key name<input class="input" bind:value={label} required maxlength="80" /></label>
      <button class="pill" type="submit" disabled={editorKey.isPending}>Create key</button>
    </form>
    <Problem error={editorKey.error} />
    {#if editorKey.data}
      <Copy label="editor setup command" text={editorCommand(system, editorKey.data.api_url, editorKey.data.api_key)} />
      <p class="notice">This key is shown once. The command keeps a copy of your old settings as <span class="code">.wakatime.cfg.bak</span>.</p>
    {/if}
  </details>
{/snippet}

<Onboard riders={progress.state === 'active' ? 'both' : 'agent'} steps={route(signUpFirst, progress.state === 'waiting' ? 1 : signUpFirst.length)} children={progress.state === 'active' ? undefined : details}>
  {#snippet head()}
    {#if progress.state === 'active'}
      <div class="onboard-head">
        <h1>You’re connected.</h1>
        <p><strong>{progress.label}</strong> has sent its first activity.</p>
      </div>
      <section class="card arrival on-ivory" data-state="active">
        <p>There’s no timer to start. Work as usual and your time appears on your dashboard.</p>
      </section>
      <p><a class="pill pill--primary" href="/dashboard">Open dashboard</a></p>
    {:else}
      <div class="onboard-head">
        <h1>Add this computer</h1>
        <p>{#if who.data}Signed in as <strong>{who.data.display_name}</strong>.{/if} <a href="/dashboard">Go to your dashboard</a></p>
      </div>
      <section class="card arrival on-ivory" data-state={progress.state} aria-live="polite">
        <div>
          <h2>{progress.state === 'paired' ? `${progress.label} is paired` : 'Waiting for this computer'}</h2>
          <p>
            {#if progress.state === 'paired'}Now work for a few minutes in your editor or with your agent. This page waits for something from that computer.
            {:else}Follow the steps below. This page updates by itself, no need to reload.{/if}
          </p>
          <Problem error={devices.error ?? health.error} />
        </div>
      </section>
    {/if}
  {/snippet}
</Onboard>
