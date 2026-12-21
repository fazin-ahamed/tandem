<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The tray panel: today on this computer, pause and resume, and the question about work found while paused. -->
<script lang="ts">
  import { marks } from '../../dashboard/src/lib/marks.ts';
  const icons = import.meta.glob<string>('../../dashboard/static/marks/*.svg', { eager:true, query:'?url&no-inline', import:'default' });
  import Kubai from './lib/Kubai.svelte';
  import Activity from './lib/Activity.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow, LogicalSize } from '@tauri-apps/api/window';
  import { onMount } from 'svelte';
  import { MARKS, TANDEM_MARK, agentName, ago, cells, clock, dur, markOf, nowAt, recentAgentReport, span, stripWindow, ticks, type State } from './lib/widget.ts';

  // Outside Tauri (a plain browser, for render checks) the state comes from the page and actions do nothing.
  const tauri = '__TAURI_INTERNALS__' in window;
  const mock = (window as unknown as { __widget?: State }).__widget ?? null;

  const desktop = tauri ? getCurrentWindow().label === 'desktop' : location.search.includes('desktop');
  let diagnostics = $state('');
  let checking = $state(false);
  let message = $state('');
  let pairing = $state(false);
  async function check() {
    if (!tauri || checking) return;
    checking = true;
    try {
      diagnostics = await invoke<string>('doctor');
    } catch (e) {
      diagnostics = String(e);
    } finally {
      checking = false;
    }
  }

  let st = $state<State | null>(mock);
  let busy = $state(false);
  let failed = $state<string | null>(null);
  /** Resume was pressed with held work, so the question shows even before the tray asks. */
  let choosing = $state(false);
  let length = $state('30');
  const now = $derived(st?.now_ms ?? Date.now());
  let root = $state<HTMLElement>();

  const mac = navigator.userAgent.includes('Mac');

  const view = $derived.by(() => {
    if (!st) return 'loading';
    if (st.error) return 'down';
    if (st.held && (st.ask || choosing)) return 'ask';
    return st.paused ? 'paused' : 'recording';
  });
  const window_ = $derived(st && !st.error ? stripWindow(st) : null);
  const lanes = $derived(st && window_ ? cells(st, window_) : null);
  const nowPos = $derived(window_ ? nowAt(window_, now) : null);

  async function call(command: string, args: Record<string, unknown> = {}) {
    if (!tauri) return;
    busy = true;
    message = '';
    pairing = false;
    failed = null;
    try {
      const next = await invoke<State | null>(command, args);
      if (next) st = next;
      if (command === 'pair') pairing = true;
      if (command === 'sync_now') message = next?.problem ? 'Check your connection.' : 'Sync complete.';
    } catch (e) {
      failed = String(e);
    } finally {
      busy = false;
    }
  }

  const pause = () => call('pause', { minutes: length === 'none' ? null : Number(length) });
  async function resume(choice: 'add' | 'drop' | null) {
    await call('resume', { choice });
    if (!failed) choosing = false;
  }
  function resumeNow() {
    if (st?.held) choosing = true;
    else resume(null);
  }
  async function keep() {
    choosing = false;
    await call('keep_paused');
  }
  const open = (path = '') => call('open_dashboard', { path });

  // The window takes the panel's height.
  $effect(() => {
    if (!tauri || desktop || !root) return;
    const panel = root;
    panel.style.maxHeight = Math.max(200, screen.availHeight - 32) + 'px';
    const observer = new ResizeObserver(() => {
      getCurrentWindow().setSize(new LogicalSize(348, Math.ceil(panel.getBoundingClientRect().height)));
    });
    observer.observe(panel);
    return () => observer.disconnect();
  });

  onMount(() => {
    const keys = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !desktop) call('hide');
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'd') {
        e.preventDefault();
        open();
      }
    };
    window.addEventListener('keydown', keys);
    let unlisten: (() => void) | undefined;
    if (tauri) {
      listen<State>('state', (e) => (st = e.payload)).then((off) => (unlisten = off));
      call('state');
    }
    return () => {
      window.removeEventListener('keydown', keys);
      unlisten?.();
    };
  });

  const synced = (s: State) => {
    if (!s.paired) return 'not paired';
    if (s.problem) return 'sending paused';
    return s.sent_ms ? `synced ${ago(s.sent_ms, now)}` : 'nothing sent yet';
  };
  const where = (s: State) => [s.computer, s.paused ? (s.paused.until_ms ? `resumes at ${clock(s.paused.until_ms)}` : 'until you resume') : synced(s)].filter(Boolean).join(' · ');
</script>

{#snippet mark(color: string)}
  <svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true"><path fill={color} fill-rule="evenodd" d={TANDEM_MARK} /></svg>
{/snippet}

{#snippet strip(s: State)}
  {#if lanes && window_}
    <div class="strip" role="img" aria-label="Today, in half hours: your time on top, your agent with you below">
      <div class="lane"><span class="lane-l">You</span><div class="cells">{#each lanes.you as c, i (i)}<i class="c {c}"></i>{/each}</div></div>
      <div class="lane"><span class="lane-l">Agent</span><div class="cells">{#each lanes.agent as c, i (i)}<i class="c {c}"></i>{/each}</div></div>
      <div class="ticks">{#each ticks(window_) as t, i (i)}<span>{t}</span>{/each}</div>
      {#if nowPos !== null && !s.held}
        <div class="now-track"><i class="now-line" style:left="{nowPos * 100}%"></i></div>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet today(s: State)}
  <div class="today">
    <div><p class="label">Today</p><p class="big num">{dur(s.day.counted_ms)}</p></div>
    <div class="split">
      <p><b class="num ink">{dur(s.day.you_ms)}</b> <span class="muted">you</span></p>
      <p><b class="num green">{dur(s.day.with_agent_ms)}</b> <span class="muted">with agent</span></p>
    </div>
  </div>
  {@render strip(s)}
{/snippet}

{#snippet recentSource(id: string | null)}
  {@const report = recentAgentReport(id)}
  {#if id && report}
    {@const m = markOf(id)}
    {@const icon = icons['../../dashboard/static/marks/' + marks[agentName(id)] + '.svg']}
    <p class="agent">
      {#if icon}
        <span class="tool-mark" style:mask-image={"url("+icon+")"} aria-hidden="true"></span>
      {:else if m}<svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true"><path fill={MARKS[m].color} d={MARKS[m].path} /></svg>{/if}
      <span aria-hidden="true">{report.visible}</span>
      <span class="visually-hidden">{report.accessible}</span>
    </p>
  {/if}
{/snippet}

{#snippet footer(s: State)}
  <div class="foot">
    <span class="mono">{s.version.startsWith('v') ? s.version : `v${s.version}`}</span>
    <button onclick={() => call('quit')} title="Close the app and widget. Recording continues."><Kubai name="power" size={13} /> Quit app</button>
  </div>
{/snippet}

<div class="panel" class:desktop class:is-ask={view === 'ask'} bind:this={root}>
  {#if view === 'loading'}
    <div class="down"><p>Reading the recorder…</p></div>
  {:else if view === 'down' && st}
    <div class="down">
      <h1>The recorder isn't answering</h1>
      <p>{st.error}</p>
      <p style="margin-top:8px">Tandem's tray needs the <code>tandem</code> command. Install it, then run <code>tandem setup</code>.</p>
    </div>
    <div class="actions"><button class="act" onclick={() => call('state')}>Try again</button></div>
    <div class="foot"><span></span><button onclick={() => call('quit')}>Quit Tandem</button></div>
  {:else if view === 'ask' && st?.held}
    {@const h = st.held}
    {@const amount = dur(Math.max(h.counted_ms, 60_000))}
    <div class="ask-head">
      <span class="ask-icon">{@render mark('#fbbf24')}</span>
      <div>
        <p class="ask-title">Looks like you're working</p>
        <p class="ask-text">
          You've been active for <b class="num ink">{amount}</b> since you paused{#if h.project}, in <span class="ink">{h.project}</span>{/if}.{#if h.agent}{' '}{agentName(h.agent)} reported activity during this pause.{/if}
        </p>
      </div>
    </div>
    <div class="body" style="padding-top:0">
      {@render strip(st)}
      <div class="found-row">
        <span class="found-key"><i class="c found"></i>Found while paused</span>
        <span class="num" style="color:var(--ink2)">{clock(h.from_ms)} to {clock(h.to_ms)}</span>
      </div>
    </div>
    {#if failed}<p class="error" style="margin-top:12px">{failed}</p>{/if}
    <div class="ask-actions">
      {#if st.paused}
        <button class="act act-primary center" disabled={busy} onclick={() => resume('add')}>Add {amount} and resume</button>
        <div class="pair">
          <button class="act act-quiet" disabled={busy} onclick={() => resume('drop')}>Resume without it</button>
          <button class="act act-quiet" disabled={busy} onclick={keep}>Keep paused</button>
        </div>
      {:else}
        <button class="act act-primary center" disabled={busy} onclick={() => resume('add')}>Add {amount}</button>
        <div class="pair">
          <button class="act act-quiet" disabled={busy} onclick={() => resume('drop')}>Discard it</button>
          <button class="act act-quiet" disabled={busy} onclick={keep}>Decide later</button>
        </div>
      {/if}
    </div>
    <p class="ask-note">Only {st.paused ? '“Resume without it”' : '“Discard it”'} deletes this work.</p>
  {:else if st}
    {@const paused = view === 'paused'}
    <div class="head">
      <div class="brand">
        <span class="logo" class:is-paused={paused}>{@render mark(paused ? '#2a1702' : '#06210f')}</span>
        <div style="min-width:0">
          <p class="status">Tandem <i class="dot" class:is-paused={paused || !!st.problem} class:is-live={!paused && !!st.current}></i>
            <span>{paused ? 'Paused' : st.problem ? 'Sync issue' : st.current ? 'Active' : 'Waiting for activity'}</span>
          </p>
          <p class="sub">{desktop ? "Today’s activity on this computer" : where(st)}</p>
        </div>
      </div>
      <div class="tools">
        {#if desktop}
          <button class="icon-btn" aria-label="Show widget" title="Show widget" onclick={() => call('widget')}><Kubai name="panel-right" /></button>
        {/if}
        <button class="icon-btn" aria-label="Settings" title="Settings" onclick={() => open('/settings')}><Kubai name="settings" /></button>
        {#if !desktop}<button class="icon-btn" aria-label="Hide widget" title="Hide widget" onclick={() => call('hide')}><Kubai name="x" /></button>{/if}
      </div>
    </div>
    <div class="workspace">
    {#if desktop && diagnostics}
      <section class="diagnostics">
        <h2><Kubai name="activity" />Connection report<button class="icon-btn" aria-label="Dismiss report" onclick={() => diagnostics = ''}><Kubai name="x" /></button></h2>
        <pre aria-live="polite">{diagnostics.trim()}</pre>
      </section>
    {:else}
    <div class="body">
      {#if desktop}
        <div class="date"><Kubai name="clock" size={15} />Today · {new Date(st.now_ms).toLocaleDateString(undefined, { weekday:'long', month:'short', day:'numeric' })}</div>
        <h1 class="big num">{dur(st.day.counted_ms)} <span>counted</span></h1>
        <div class="metrics">
          <div>You alone<b>{dur(st.day.you_ms)}</b></div>
          <div>With agent<b>{dur(st.day.with_agent_ms)}</b></div>
          <div title="Excluded from counted time">Agent alone<b>{dur(st.day.agent_alone_ms)}</b></div>
        </div>
        <Activity state={st} />
      {:else}
        {@render today(st)}
      {/if}
      {#if paused && st.paused}
        <div class="card is-paused">
          <span class="pause-icon"><Kubai name="pause" /></span>
          <div>
            <strong>Recording is paused</strong>
            <p>
              {#if st.paused.since_ms}Since {clock(st.paused.since_ms)}{#if st.paused.until_ms}, for {span(st.paused.until_ms - st.paused.since_ms)}{/if}.{/if}
              If you start working, Tandem asks first.
            </p>
          </div>
        </div>
      {:else if st.current}
        <div class="card">
          <div class="card-top"><span>Current session</span><span class="num">since {clock(st.current.since_ms)}</span></div>
          <div class="card-row">
            <div style="min-width:0">
              <p class="project">{st.current.project ?? 'A project'}</p>
              {@render recentSource(st.current.agent)}
            </div>
            <p class="mid num">{dur(st.current.counted_ms)}</p>
          </div>
        </div>
      {:else}
        <div class="card quiet"><Kubai name="activity" /><span>{st.paired ? 'No current session. Start working in a connected tool.' : 'Activity stays on this computer until you pair it.'}</span></div>
      {/if}
      {#if st.held && !paused}
        <button class="notice" onclick={() => (choosing = true)}>
          <span><b class="num">{dur(Math.max(st.held.counted_ms, 60_000))}</b> held from your pause</span><span class="muted">Review</span>
        </button>
      {/if}
    </div>
    {/if}
    <div class="actions">
      {#if desktop}
        <h2><Kubai name="monitor" />This computer</h2>
        <div class="device">
          <strong>{st.computer || 'Local recorder'}</strong>
          <p class="muted">{synced(st)}</p>
          {#if st.problem}<p class="problem">{st.problem}</p>{/if}
        </div>
      {/if}
      {#if !st.paired || st.problem}
        <button class="act act-primary" disabled={busy} onclick={() => call('pair')}><Kubai name="plug" />{st.paired ? 'Pair again' : 'Pair this computer'}</button>
      {/if}
      {#if st.paired && (desktop || st.problem)}
        <button class="act" disabled={busy} onclick={() => call('sync_now')}><Kubai name="sync" />Sync now</button>
      {/if}
      {#if failed}<p class="error" role="alert">{failed}</p>{/if}
      {#if pairing && (!st.paired || st.problem)}<p class="feedback" role="status">Approve this computer in your browser.</p>{/if}
      {#if message}<p class="feedback" role="status">{message}</p>{/if}
      {#if paused}
        <button class="act act-primary" disabled={busy} onclick={resumeNow}>
          <Kubai name="play" />Resume now
        </button>
      {:else}
        <div class="pause-row">
          <button class="act" disabled={busy} onclick={pause}>
            <Kubai name="pause" />
            Pause recording
          </button>
          <select class="length" aria-label="Pause for" bind:value={length}>
            <option value="30">30 min</option>
            <option value="60">1 hour</option>
            <option value="120">2 hours</option>
            <option value="none">Until I resume</option>
          </select>
        </div>
      {/if}
      {#if desktop}
        <button class="act" disabled={checking} onclick={check}><Kubai name="circle-check" />{checking ? 'Checking…' : 'Check connections'}</button>
        <h2 class="dashboard-title">Dashboard</h2>
      {:else}
        <button class="act" onclick={() => call('desktop')}><Kubai name="monitor" />Open Tandem</button>
      {/if}
      <button class="act" onclick={() => open()}>
        <Kubai name="layout-dashboard" /><span class="grow">{desktop ? 'Overview' : 'Dashboard overview'}</span><span class="kbd">{mac ? '⌘D' : 'Ctrl D'}</span>
      </button>
      <button class="act" onclick={() => open('/sessions')}><Kubai name="history" />Sessions</button>
      {#if desktop}
        <button class="act" onclick={() => open('/leaderboard')}><Kubai name="activity" />Leaderboard</button>
        <button class="act" onclick={() => open('/settings')}><Kubai name="settings" />Settings</button>
      {/if}
    </div>
    </div>
    {@render footer(st)}
  {/if}
</div>
