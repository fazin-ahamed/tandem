<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The widget from the tray: today at a glance, one click to pause, and the question about work found while paused. -->
<script lang="ts">
  import { getCurrentWindow, LogicalSize } from '@tauri-apps/api/window';
  import Down from './Down.svelte';
  import Found from './Found.svelte';
  import Held from './Held.svelte';
  import Kubai from './Kubai.svelte';
  import Mark from './Mark.svelte';
  import Now from './Now.svelte';
  import SplitBar from './SplitBar.svelte';
  import Strip from './Strip.svelte';
  import { mac, recorder, tauri } from './recorder.svelte.ts';
  import { dur, status, synced } from './widget.ts';

  const st = $derived(recorder.st);
  const view = $derived(recorder.view);
  const lengths = [
    { minutes: 30, label: '30m', says: 'Pause for 30 minutes' },
    { minutes: 60, label: '1h', says: 'Pause for 1 hour' },
    { minutes: 120, label: '2h', says: 'Pause for 2 hours' },
    { minutes: null, label: '∞', says: 'Pause until I resume' },
  ];
  let root = $state<HTMLElement>();

  // The window takes the panel's height.
  $effect(() => {
    if (!tauri || !root) return;
    const panel = root;
    panel.style.maxHeight = Math.max(200, screen.availHeight - 32) + 'px';
    const observer = new ResizeObserver(() => {
      void getCurrentWindow().setSize(new LogicalSize(348, Math.ceil(panel.getBoundingClientRect().height)));
    });
    observer.observe(panel);
    return () => observer.disconnect();
  });
</script>

{#snippet quit()}
  <button title="Close the app and widget. Recording continues." onclick={() => recorder.call('quit')}><Kubai name="power" size={13} />Quit</button>
{/snippet}

<div class="widget" class:is-ask={view === 'ask'} bind:this={root}>
  {#if view === 'loading'}
    <p class="empty">Reading the recorder…</p>
  {:else if view === 'down'}
    <Down error={st!.error!} />
    <footer class="w-foot"><span></span>{@render quit()}</footer>
  {:else if view === 'ask' && st?.held}
    <Found st={{ ...st, held: st.held }} />
  {:else if st}
    {@const now = status(st)}
    <header class="w-head">
      <span class="w-brand"><Mark size={20} />tandem</span>
      <span class="status {now.tone}"><i class="dot"></i>{now.label}</span>
      <button class="icon-btn" aria-label="Settings" title="Settings" onclick={() => recorder.open('/settings')}><Kubai name="settings" size={16} /></button>
      <button class="icon-btn" aria-label="Hide widget" title="Hide widget" onclick={() => recorder.call('hide')}><Kubai name="x" size={15} /></button>
    </header>

    <section class="w-total" aria-label="Today">
      <p class="label">Today</p>
      <p class="huge num">{dur(st.day.counted_ms)}</p>
      <SplitBar day={st.day} />
      <p class="legend">
        <span class="key you">You <b class="num">{dur(st.day.you_ms)}</b></span>
        <span class="key with">With agent <b class="num">{dur(st.day.with_agent_ms)}</b></span>
      </p>
    </section>

    <div class="w-body">
      <Strip {st} />
      <Now {st} />
      <Held {st} />
      {#if st.problem}<p class="problem">{st.problem}</p>{/if}
      {#if !st.paired || st.problem}
        <div class="w-row">
          <button class="btn btn-primary" disabled={recorder.busy} onclick={() => recorder.call('pair')}><Kubai name="plug" size={14} />{st.paired ? 'Pair again' : 'Pair this computer'}</button>
          {#if st.paired}<button class="btn" disabled={recorder.busy} onclick={() => recorder.call('sync_now')}><Kubai name="sync" size={14} />Sync now</button>{/if}
        </div>
      {/if}
      {#if recorder.failed}<p class="error" role="alert">{recorder.failed}</p>{/if}
      {#if recorder.pairing && (!st.paired || st.problem)}<p class="note" role="status">Approve this computer in your browser.</p>{/if}
      {#if recorder.message}<p class="note" role="status">{recorder.message}</p>{/if}

      {#if st.paused}
        <button class="btn btn-primary wide" disabled={recorder.busy} onclick={recorder.resumeNow}><Kubai name="play" size={14} />Resume now</button>
      {:else}
        <div class="pause-chips" role="group" aria-label="Pause recording">
          <span><Kubai name="pause" size={14} />Pause</span>
          {#each lengths as length (length.label)}
            <button aria-label={length.says} title={length.says} disabled={recorder.busy} onclick={() => recorder.pause(length.minutes)}>{length.label}</button>
          {/each}
        </div>
      {/if}

      <div class="w-row">
        <button class="btn" onclick={() => recorder.call('desktop')}><Kubai name="monitor" size={15} />Open Tandem</button>
        <button class="btn" title="Dashboard ({mac ? '⌘D' : 'Ctrl D'})" onclick={() => recorder.open()}><Kubai name="layout-dashboard" size={15} />Dashboard</button>
        <button class="btn square" aria-label="Sessions" title="Sessions" onclick={() => recorder.open('/sessions')}><Kubai name="history" size={15} /></button>
      </div>
    </div>

    <footer class="w-foot">
      <span>{st.computer ? `${st.computer} · ` : ''}{synced(st).toLowerCase()} · <span class="mono">{st.version.startsWith('v') ? st.version : `v${st.version}`}</span></span>
      {@render quit()}
    </footer>
  {/if}
</div>
