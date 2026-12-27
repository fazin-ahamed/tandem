<!-- SPDX-License-Identifier: AGPL-3.0-only
     Add this computer: pick the system, install, approve in the browser, and watch that computer’s
     first activity arrive. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import { route, signUpFirst } from '#lib/onboard.ts';
  import { keys, me as meQuery } from '#lib/queries.ts';
  import { attempt, approvalChannel, current, type Approval, detect, download, editorCommand, HOSTED, releasePage, RELEASE, systems, type System } from '#lib/setup.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Problem from '#lib/ui/Problem.svelte';

  const client = useQueryClient();
  const who = createQuery(meQuery);
  let system = $state<System | null>(detect(navigator.userAgent, navigator.maxTouchPoints));
  const account = $derived(who.data?.id ?? '');
  let now = $state(Date.now());
  let approvals = $state<Approval[]>([]);
  let chosen = $state('');
  const visible = $derived(approvals.filter(a => current(a, account, now)));
  const selected = $derived(approvals.find(a => a.id === chosen && a.account === account));
  const storageKey = 'tandem.setup.selection';
  function select(id: string) {
    chosen = id;
    try {
      if (id) sessionStorage.setItem(storageKey, JSON.stringify(approvals.find(a => a.id === id)));
      else sessionStorage.removeItem(storageKey);
    } catch { /* The choice then lasts only while this page is open. */ }
  }
  onMount(() => {
    try {
      const saved = JSON.parse(sessionStorage.getItem(storageKey) ?? 'null');
      if (saved?.id && current(saved, saved.account, Date.now())) {
        approvals = [saved];
        chosen = saved.id;
      } else sessionStorage.removeItem(storageKey);
    } catch { /* A fresh approval still works in a private window. */ }
    const tick = setInterval(() => now = Date.now(), 4000);
    let channel: BroadcastChannel | undefined;
    try {
      channel = new BroadcastChannel(approvalChannel);
      channel.onmessage = ({data}: MessageEvent<Approval>) => {
        if (!data?.id || !current(data, account, Date.now())) return;
        now = Date.now();
        approvals = [...visible.filter(a => a.id !== data.id), data];
      };
    } catch { /* Device settings also work across separate browsers. */ }
    return () => { clearInterval(tick); channel?.close(); };
  });

  let completed = $state('');
  const tracking = $derived(!!selected && current(selected, account, now));
  const devices = createQuery(() => ({
    queryKey: [...keys.devices, 'setup', account, chosen],
    queryFn: () => unwrap(api.GET('/api/v1/devices')),
    enabled: tracking,
    refetchInterval: completed === chosen ? false : 4000,
  }));
  const registered = $derived(tracking && devices.data?.some(d => d.id === chosen));
  const health = createQuery(() => ({
    queryKey: [...keys.integrations, 'setup', account, chosen],
    queryFn: () => unwrap(api.GET('/api/v1/integrations')),
    enabled: !!registered,
    refetchInterval: q => q.state.data?.some(d => d.id === chosen && d.last_activity_at) ? false : 4000,
  }));
  const progress = $derived(attempt(selected, account, now, devices.data, health.data));

  $effect(() => { completed = progress.state === 'active' ? progress.id : ''; });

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

  {#if !system}
    <p>Use Tandem on a computer. Open this link there, or pick a system above to see the steps.</p>
    <Copy label="setup link" text={location.origin + '/setup'} />
  {:else}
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
      <p>Run this with Python 3 in {system === 'windows' ? 'PowerShell' : 'your terminal'}. Paste the key only at the hidden prompt.</p>
      <Copy label="editor setup command" text={editorCommand(system, editorKey.data.api_url)} />
      <Copy label="editor key" text={editorKey.data.api_key} />
      <p>Prefer to edit by hand? Under <code>[settings]</code>, set <code>api_url</code> to <code>{editorKey.data.api_url}</code> and <code>api_key</code> to this key.</p>
      <p class="notice">This key is shown once. The command preserves unrelated settings. To undo it, restore the printed backup (or remove the new file if none existed), then revoke this key in Settings.</p>
    {/if}
  </details>
  {/if}
{/snippet}

<Onboard riders={progress.state === 'active' ? 'both' : 'agent'} steps={route(signUpFirst, progress.state === 'waiting' ? 1 : signUpFirst.length)} children={progress.state === 'active' ? undefined : details}>
  {#snippet head()}
    {#if progress.state === 'active'}
      <div class="onboard-head">
        <h1>You’re connected.</h1>
        <p><strong>{progress.label}</strong> has sent its first activity.</p>
      </div>
      <section class="card arrival on-ivory" data-state="active">
        <p>Tandem saved project activity from this computer. The dashboard shows how much human time counted after processing.</p>
      </section>
      <p><a class="pill pill--primary" href="/dashboard">Open dashboard</a> <button type="button" class="pill" onclick={() => select('')}>Check another computer</button></p>
    {:else}
      <div class="onboard-head">
        <h1>Add this computer</h1>
        <p>{#if who.data}Signed in as <strong>{who.data.display_name}</strong>.{/if} <a href="/dashboard">Go to your dashboard</a></p>
      </div>
      <section class="card arrival on-ivory" data-state={progress.state} aria-live="polite">
        <div>
          <h2>{progress.state === 'paired' ? `${progress.label} is paired` : progress.state === 'expired' ? 'Setup check expired' : progress.state === 'approved' ? 'Approved, waiting for the recorder' : visible.length ? 'Which computer did you approve?' : 'Waiting for this computer'}</h2>
          <p>
            {#if progress.state === 'paired'}Waiting for a project event. Edit a file in a connected project. If you’re offline, queued work can arrive when you reconnect.
            {:else if progress.state === 'expired'}Check your devices before repeating setup. This check can’t confirm the installation.
            {:else if progress.state === 'approved'}Keep the recorder open while it finishes pairing.
            {:else if visible.length}Choose the approval from your installation. Other computers won’t complete this check.
            {:else}Keep this tab open and approve setup in the same browser profile. If you approved elsewhere, check your devices.{/if}
          </p>
          {#each visible as a (a.id)}
            <button class="pill" type="button" aria-pressed={a.id === chosen} onclick={() => select(a.id)}>{a.label} · {new Date(a.issued).toLocaleTimeString()} · {a.id.slice(0,8)}</button>
          {/each}
          {#if selected}<button class="pill" type="button" onclick={() => select('')}>Stop checking</button>{/if}
          <p><a href="/settings?section=devices">Check devices</a> · Run <code>tandem doctor</code> to check your tools.</p>
          <Problem error={devices.error ?? health.error} retry={() => devices.error ? devices.refetch() : health.refetch()} />
        </div>
      </section>
    {/if}
  {/snippet}
</Onboard>
