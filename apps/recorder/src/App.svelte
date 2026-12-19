<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The tray panel: today on this computer, pause and resume, and the question about work found while paused. -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow, LogicalSize } from '@tauri-apps/api/window';
  import { onMount, tick } from 'svelte';
  import { MARKS, TANDEM_MARK, agentName, ago, cells, clock, dur, markOf, nowAt, span, stripWindow, ticks, type State } from './lib/widget.ts';

  // Outside Tauri (a plain browser, for render checks) the state comes from the page and actions do nothing.
  const tauri = '__TAURI_INTERNALS__' in window;
  const mock = (window as unknown as { __widget?: State }).__widget ?? null;

  let st = $state<State | null>(mock);
  let busy = $state(false);
  let failed = $state<string | null>(null);
  /** Resume was pressed with held work, so the question shows even before the tray asks. */
  let choosing = $state(false);
  let length = $state('30');
  let now = $state(Date.now());
  let root = $state<HTMLElement>();

  const mac = navigator.userAgent.includes('Mac');

  const view = $derived.by(() => {
    if (!st) return 'loading';
    if (st.error) return 'down';
    if (st.held && (st.ask || choosing)) return 'ask';
    return st.paused ? 'paused' : 'recording';
  });
  const window_ = $derived(st && !st.error ? stripWindow(st) : null);
  const lanes = $derived(st && window_ ? cells({ ...st, now_ms: now }, window_) : null);
  const nowPos = $derived(window_ ? nowAt(window_, now) : null);

  async function call(command: string, args: Record<string, unknown> = {}) {
    if (!tauri) return;
    busy = true;
    failed = null;
    try {
      const next = await invoke<State | null>(command, args);
      if (next) st = next;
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
    void view;
    void st;
    void failed;
    if (!tauri || !root) return;
    tick().then(() => {
      if (root) getCurrentWindow().setSize(new LogicalSize(348, Math.ceil(root.getBoundingClientRect().height)));
    });
  });

  onMount(() => {
    const clockTimer = setInterval(() => (now = Date.now()), 1000);
    const keys = (e: KeyboardEvent) => {
      if (e.key === 'Escape') call('hide');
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
      clearInterval(clockTimer);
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

{#snippet agentLine(id: string, working: boolean)}
  {@const m = markOf(id)}
  <p class="agent">
    {#if m}<svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true"><path fill={MARKS[m].color} d={MARKS[m].path} /></svg>{/if}
    {agentName(id)}{working ? ' working' : ''}
    {#if working}<span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>{/if}
  </p>
{/snippet}

{#snippet footer(s: State)}
  <div class="foot">
    <span class="mono">{s.version.startsWith('v') ? s.version : `v${s.version}`}</span>
    <button onclick={() => call('quit')}>Quit Tandem</button>
  </div>
{/snippet}

<div class="panel" class:is-ask={view === 'ask'} bind:this={root}>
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
          You've been active for <b class="num ink">{amount}</b> since you paused{#if h.project}, in <span class="ink">{h.project}</span>{/if}{#if h.agent}{' '}with {agentName(h.agent)}{/if}.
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
    <p class="ask-note">If you don't add it, these {amount} are discarded.</p>
  {:else if st}
    {@const paused = view === 'paused'}
    <div class="head">
      <div class="brand">
        <span class="logo" class:is-paused={paused}>{@render mark(paused ? '#2a1702' : '#06210f')}</span>
        <div style="min-width:0">
          <p class="status"><i class="dot" class:is-paused={paused} class:is-live={!paused}></i>{paused ? 'Paused' : 'Recording'}</p>
          <p class="sub">{where(st)}</p>
        </div>
      </div>
      <button class="icon-btn" aria-label="Settings" onclick={() => open('/settings')}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33a1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z" /></svg>
      </button>
    </div>
    <div class="body">
      {@render today(st)}
      {#if paused && st.paused}
        <div class="card is-paused">
          <span class="pause-icon"><svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><rect x="2" y="1" width="3" height="10" rx="1" fill="currentColor" /><rect x="7" y="1" width="3" height="10" rx="1" fill="currentColor" /></svg></span>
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
          <div class="card-top"><span>Now</span><span class="num">since {clock(st.current.since_ms)}</span></div>
          <div class="card-row">
            <div style="min-width:0">
              <p class="project">{st.current.project ?? 'A project'} <span>project</span></p>
              {#if st.current.agent}{@render agentLine(st.current.agent, true)}{/if}
            </div>
            <p class="mid num">{dur(st.current.counted_ms)}</p>
          </div>
        </div>
      {/if}
      {#if st.held && !paused}
        <button class="notice" onclick={() => (choosing = true)}>
          <span><b class="num">{dur(Math.max(st.held.counted_ms, 60_000))}</b> held from your pause</span><span class="muted">Review</span>
        </button>
      {/if}
    </div>
    {#if failed}<p class="error" style="margin-top:12px">{failed}</p>{/if}
    <div class="actions">
      {#if paused}
        <button class="act act-primary" disabled={busy} onclick={resumeNow}>
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 1.5v9l8-4.5z" fill="currentColor" /></svg>Resume now
        </button>
      {:else}
        <div class="pause-row">
          <button class="act" disabled={busy} onclick={pause}>
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><rect x="2" y="1" width="3" height="10" rx="1" fill="currentColor" /><rect x="7" y="1" width="3" height="10" rx="1" fill="currentColor" /></svg>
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
      <button class="act" onclick={() => open()}>
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><rect x="1" y="1" width="4" height="4" rx="1" /><rect x="7" y="1" width="4" height="4" rx="1" /><rect x="1" y="7" width="4" height="4" rx="1" /><rect x="7" y="7" width="4" height="4" rx="1" /></svg>
        <span class="grow">Open dashboard</span><span class="kbd">{mac ? '⌘D' : 'Ctrl D'}</span>
      </button>
      {#if !st.paired}
        <button class="act" onclick={() => call('pair')}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><rect x="1.5" y="2" width="9" height="6" rx="1" /><path d="M.5 10.5h11" /></svg>
          Add this computer
        </button>
      {/if}
    </div>
    {@render footer(st)}
  {/if}
</div>
