<!-- SPDX-License-Identifier: AGPL-3.0-only
     Add this computer: pick the system, install, approve in the browser, and watch that computer’s
     first activity arrive. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import TandemBike from '#lib/components/TandemBike.svelte';
  import { route, signUpFirst } from '#lib/onboard.ts';
  import { keys, me as meQuery } from '#lib/queries.ts';
  import { attempt, detect, download, editorCommand, installCommand, releasePage, RELEASE, systems, type System } from '#lib/setup.ts';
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

<Onboard wide steps={route(signUpFirst, progress.state === 'waiting' ? 1 : signUpFirst.length)}>
  {#if progress.state === 'active'}
    <div class="onboard-head">
      <h1>You’re connected.</h1>
      <p><strong>{progress.label}</strong> has sent its first activity.</p>
    </div>
    <section class="card arrival" data-state="active">
      <p>There’s no timer to start. Work as usual and your time appears on your dashboard.</p>
      <TandemBike riders="both" moving />
    </section>
    <p><a class="pill pill--primary" href="/">Open dashboard</a></p>
  {:else}
  <div class="onboard-head">
    <h1>Add this computer</h1>
    <p>{#if who.data}Signed in as <strong>{who.data.display_name}</strong>.{/if} <a href="/">Go to your dashboard</a></p>
  </div>

  <section class="card arrival" data-state={progress.state} aria-live="polite">
    <div>
      <h2>{progress.state === 'paired' ? `${progress.label} is paired` : 'Waiting for this computer'}</h2>
      <p>
        {#if progress.state === 'paired'}Now work for a few minutes in your editor or with your agent. This page waits for something from that computer.
        {:else}Follow the steps below. This page updates by itself, no need to reload.{/if}
      </p>
      <Problem error={devices.error ?? health.error} />
    </div>
    <TandemBike riders={progress.state === 'paired' ? 'you' : 'agent'} />
  </section>

  <div class="range-tabs" role="group" aria-label="Your system">
    {#each systems as option (option.id)}
      <button type="button" class="range-tab" aria-pressed={system === option.id} onclick={() => (system = option.id)}>{option.label}</button>
    {/each}
  </div>

  <ol class="steps">
    <li class="card panel">
      <span class="step-number" aria-hidden="true">1</span>
      <h2>Install the recorder</h2>
      {#if system === 'linux'}
        <p>Paste this into a terminal. It installs <span class="code">tandem</span> for your user, without sudo, then opens your browser to approve it. <a href="/install.sh" data-sveltekit-reload>Download the script to check it</a></p>
        <Copy label="install command" text={installCommand('linux', location.origin)} />
      {:else if system === 'windows'}
        <p>Paste this into PowerShell. It installs Tandem for your user, then opens your browser to approve it. <a href="/windows.txt" data-sveltekit-reload>Download the script to check it</a></p>
        <Copy label="install command" text={installCommand('windows', location.origin)} />
        <details>
          <summary>Prefer a download?</summary>
          <p><a href={download('tandem-recorder-x86_64-pc-windows-msvc.zip')}>Download the zip</a>, extract it and double-click <span class="code">tandem.exe</span>.</p>
          <p class="notice">The beta isn’t code-signed. If Windows shows a blue warning, choose <strong>More info</strong>, then <strong>Run anyway</strong>.</p>
        </details>
      {:else}
        <p>Download the disk image for your Mac, open it and double-click <span class="code">Tandem</span>.</p>
        <div class="actions" style="justify-content: flex-start">
          <a class="pill pill--primary" href={download('tandem-recorder-aarch64-apple-darwin.dmg')}>Apple silicon (.dmg)</a>
          <a class="pill" href={download('tandem-recorder-x86_64-apple-darwin.dmg')}>Intel (.dmg)</a>
        </div>
        <p class="notice">The beta isn’t signed with Apple. The first time, macOS blocks it: open <strong>System Settings</strong>, <strong>Privacy &amp; Security</strong>, then choose <strong>Open Anyway</strong>.</p>
        <details>
          <summary>Prefer a terminal?</summary>
          <div class="mt-2"><Copy label="install command" text={installCommand('mac', location.origin)} /></div>
        </details>
      {/if}
      <p class="text-muted">Version {RELEASE}. <a href={releasePage} rel="noreferrer">Checksums and other downloads</a></p>
    </li>
    <li class="card panel">
      <span class="step-number" aria-hidden="true">2</span>
      <h2>Approve it in your browser</h2>
      <p>Setup opens this site in your browser. Check the name and choose <strong>Approve</strong>.</p>
      <!-- The disk image wording follows RELEASE: a build after v3.0.0-beta.2 asks in a dialog first. -->
      <p>It also connects the editors and coding agents it finds. {system === 'mac' ? 'Opened from the disk image, it does this without asking.' : 'It lists every change and asks first.'} Running <span class="code">tandem uninstall</span> removes them.</p>
    </li>
    <li class="card panel">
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
  {/if}
</Onboard>
