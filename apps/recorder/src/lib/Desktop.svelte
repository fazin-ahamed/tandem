<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The desktop window: today on this computer, what is connected, and the way into the dashboard. -->
<script lang="ts">
  import Activity from './Activity.svelte';
  import Down from './Down.svelte';
  import Found from './Found.svelte';
  import Held from './Held.svelte';
  import Kubai from './Kubai.svelte';
  import Lanes from './Lanes.svelte';
  import Mark from './Mark.svelte';
  import Now from './Now.svelte';
  import PauseMenu from './PauseMenu.svelte';
  import Report from './Report.svelte';
  import SplitBar from './SplitBar.svelte';
  import Titlebar from './Titlebar.svelte';
  import { mac, recorder } from './recorder.svelte.ts';
  import { dur, status, synced } from './widget.ts';

  const st = $derived(recorder.st);
  const view = $derived(recorder.view);
  let tab = $state<'today' | 'connections'>(recorder.report ? 'connections' : 'today');
  const web = [
    { label: 'Overview', path: '', icon: 'layout-dashboard' },
    { label: 'Sessions', path: '/sessions', icon: 'history' },
    { label: 'Leaderboard', path: '/leaderboard', icon: 'podium' },
    { label: 'Settings', path: '/settings', icon: 'settings' },
  ] as const;
  function connections() {
    tab = 'connections';
    void recorder.check();
  }
</script>

<div class="window" class:mac>
  <aside class="sidebar">
    <div class="side-brand" data-tauri-drag-region><Mark size={22} /><span>tandem</span></div>
    <nav aria-label="Main">
      <button class="nav" aria-current={tab === 'today' ? 'page' : undefined} title="Today" onclick={() => (tab = 'today')}><Kubai name="clock" /><span>Today</span></button>
      <button class="nav" aria-current={tab === 'connections' ? 'page' : undefined} title="Connections" onclick={connections}><Kubai name="plug" /><span>Connections</span></button>
      <p class="nav-head">Dashboard</p>
      {#each web as item (item.label)}
        <button class="nav" title="{item.label}, in the dashboard" onclick={() => recorder.open(item.path)}>
          <Kubai name={item.icon} /><span>{item.label}</span><i class="out"><Kubai name="arrow-up-right" size={12} /></i>
        </button>
      {/each}
    </nav>
    {#if st && !st.error}
      <div class="device">
        <p class="device-name"><i class="dot" class:warn={!st.paired || !!st.problem}></i><span>{st.computer || 'This computer'}</span></p>
        <p>{synced(st)}</p>
        {#if st.problem}<p class="problem">{st.problem}</p>{/if}
        <div class="device-actions">
          {#if !st.paired || st.problem}
            <button class="btn btn-primary" disabled={recorder.busy} onclick={() => recorder.call('pair')}><Kubai name="plug" size={14} />{st.paired ? 'Pair again' : 'Pair'}</button>
          {/if}
          {#if st.paired}
            <button class="btn" disabled={recorder.busy} onclick={() => recorder.call('sync_now')}><Kubai name="sync" size={14} />Sync now</button>
          {/if}
          <button class="btn" onclick={() => recorder.call('widget')}><Kubai name="panel-right" size={14} />Widget</button>
        </div>
        {#if recorder.pairing && (!st.paired || st.problem)}<p role="status">Approve this computer in your browser.</p>{/if}
        {#if recorder.message}<p role="status">{recorder.message}</p>{/if}
      </div>
      <div class="side-foot">
        <span class="mono">{st.version.startsWith('v') ? st.version : `v${st.version}`}</span>
        <button title="Close the app and widget. Recording continues." onclick={() => recorder.call('quit')}><Kubai name="power" size={13} />Quit</button>
      </div>
    {/if}
  </aside>

  <div class="main">
    <Titlebar />
    <main class="scroll">
      {#if view === 'loading'}
        <p class="empty">Reading the recorder…</p>
      {:else if view === 'down'}
        <Down error={st!.error!} />
      {:else if view === 'ask' && st?.held}
        <div class="card ask"><Found st={{ ...st, held: st.held }} /></div>
      {:else if st}
        {#if recorder.failed}<p class="error" role="alert">{recorder.failed}</p>{/if}
        {#if tab === 'connections'}
          <Report />
        {:else}
          {@const now = status(st)}
          <header class="page-head">
            <div>
              <h1>Today</h1>
              <p>{new Date(st.now_ms).toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' })}</p>
            </div>
            <div class="head-actions">
              <span class="status {now.tone}"><i class="dot"></i>{now.label}</span>
              {#if st.paused}
                <button class="btn btn-primary" disabled={recorder.busy} onclick={recorder.resumeNow}><Kubai name="play" size={14} />Resume now</button>
              {:else}
                <PauseMenu disabled={recorder.busy} onpick={recorder.pause} />
              {/if}
            </div>
          </header>
          <Held {st} />
          <div class="today-grid">
            <section class="card total wide" aria-label="Today's total">
              <div class="total-top">
                <div>
                  <p class="huge num">{dur(st.day.counted_ms)}</p>
                  <p class="label">counted</p>
                </div>
                <dl class="kinds">
                  <div><dt class="key you">You</dt><dd class="num">{dur(st.day.you_ms)}</dd></div>
                  <div><dt class="key with">With agent</dt><dd class="num">{dur(st.day.with_agent_ms)}</dd></div>
                  <div title="Excluded from counted time"><dt class="key alone">Agent alone</dt><dd class="num">{dur(st.day.agent_alone_ms)}</dd></div>
                </dl>
              </div>
              <SplitBar day={st.day} />
            </section>
            <div class="wide"><Lanes {st} /></div>
            <Now {st} />
            <Activity state={st} />
          </div>
        {/if}
      {/if}
    </main>
  </div>
</div>
