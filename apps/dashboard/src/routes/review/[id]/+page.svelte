<!-- SPDX-License-Identifier: AGPL-3.0-only
     One sent project, for whoever answers it: its time, the things to try, what was checked, and the answer. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { tick, untrack } from 'svelte';
  import { api, ApiError, unwrap, type Schemas } from '#lib/api/client.ts';
  import Icon from '#lib/components/Icon.svelte';
  import TimeSent from '#lib/components/TimeSent.svelte';
  import { keys, queue as queueQuery } from '#lib/queries.ts';
  import Investigation from './Investigation.svelte';
  import { getFilters, matches } from '../desk.ts';
  import Meter from '#lib/components/Meter.svelte';
  import { approvedBefore, count, dates, KIND, on, STATE, time, totals, utc } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Segmented from '#lib/ui/Segmented.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  type Mode = 'approve' | 'fixes' | 'decline';

  const id = $derived(page.params.id ?? '');
  const client = useQueryClient();
  const load = createQuery(() => ({ queryKey: [...keys.review, id], gcTime: 0, refetchOnWindowFocus: false, queryFn: () => unwrap(api.GET('/api/v1/review/{id}', { params: { path: { id } } })) }));
  const it = $derived(load.data);
  const check = createQuery(() => ({
    queryKey: [...keys.review, id, 'evidence', it?.version],
    enabled: !!it?.days,
    gcTime: 0,
    refetchOnWindowFocus: false,
    // The checks run on the server after sending, which can take a minute.
    refetchInterval: (query) => (query.state.data?.checks.some((c) => c.state === 'waiting') ? 5000 : false),
    queryFn: () => unwrap(api.GET('/api/v1/review/{id}/evidence', { params: { path: { id } } })),
  }));
  const found = $derived(check.data?.version === it?.version ? (check.data?.findings ?? []) : []);
  const conflicts = $derived(found.filter((f) => f.weight === 'conflict').length);
  const asks = $derived(found.filter((f) => f.weight === 'ask').length);
  const queue = createQuery(queueQuery);
  const filters = getFilters();
  const list = $derived(matches(queue.data, filters));
  const index = $derived(list.findIndex(item => item.id === id));
  const next = $derived(index < 0 ? undefined : list[index + 1] ?? (index > 0 ? list[0] : undefined));
  const tabs = ['Project', 'Time', 'Investigation', 'History'] as const;
  let tab = $state<typeof tabs[number]>('Project');
  let holding = $state(false);
  let question = $state('');
  const sum = $derived(totals(it?.days ?? []));

  let works = $state<(boolean | null)[]>([]);
  let mode = $state<Mode>('approve');
  let cuts = $state<{ minutes: number; why: string; days?: string[] }[]>([]);
  let cutting = $state(false);
  let minutes = $state<number | null>(null);
  let why = $state('');
  let fixes = $state<string[]>(['']);
  let note = $state('');
  // Reset the decision when the submission changes, including a reply from the maker.
  const version = $derived(it ? `${it.id}:${it.version}` : '');
  $effect(() => {
    if (!version) return;
    untrack(() => {
      tab = it!.state === 'held' ? 'Investigation' : 'Project';
      holding = false;
      question = '';
      works = it!.features.map(() => null);
      [mode, cuts, cutting, minutes, why, fixes, note] = ['approve', [], false, null, '', [''], ''];
      give.reset();
    });
  });

  const off = $derived(cuts.reduce((sum, cut) => sum + cut.minutes * 60_000, 0));
  const counts = $derived(Math.max(0, (it?.total_ms ?? 0) - off));
  const untried = $derived(works.filter((w) => w === null).length);
  const broken = $derived((it?.features ?? []).filter((_, i) => works[i] === false));
  const last = $derived(it?.answers.at(-1));
  const fixList = $derived(fixes.map((f) => f.trim()).filter(Boolean));

  function mark(i: number, value: boolean) {
    works[i] = works[i] === value ? null : value;
    // What doesn't work is the first thing to fix.
    const feature = it!.features[i];
    const line = `“${feature}” doesn’t work`.slice(0, 200);
    if (works[i] === false) {
      mode = 'fixes';
      if (!fixes.includes(line)) fixes = [...fixes.filter((f) => f.trim()), line];
    } else {
      fixes = fixes.filter((f) => f !== line);
      if (!fixes.length) fixes = [''];
      if (mode === 'fixes' && !broken.length && !fixList.length) mode = 'approve';
    }
  }

  function cut(event: SubmitEvent) {
    event.preventDefault();
    if (!minutes) return;
    cuts.push({ minutes, why: why.trim() });
    [cutting, minutes, why] = [false, null, ''];
  }

  // A finding fills in the question or the cut. The person still reads it and sends it.
  async function ask(text: string) {
    question = question.trim() ? `${question.trim()}\n\n${text}` : text;
    holding = true;
    await tick();
    document.getElementById('question')?.focus();
  }
  function cuttable(f: Schemas['ReviewFinding']) {
    if (cuts.some((c) => c.days?.some((d) => f.days?.includes(d)))) return 'done';
    return cuts.length < 10 && Math.floor((f.affected_ms ?? 0) / 60_000) >= 1 && counts - (f.affected_ms ?? 0) >= 60_000 ? 'yes' : 'no';
  }
  function cutFor(f: Schemas['ReviewFinding']) {
    const taken = { minutes: Math.floor(f.affected_ms! / 60_000), why: `${f.title}, ${dates(f.days ?? [])}`, days: f.days };
    cuts.push(taken);
    [mode, holding] = ['approve', false];
    toast(`${time(taken.minutes * 60_000)} taken off`, { label: 'Undo', run: () => (cuts = cuts.filter((c) => c.why !== taken.why)) });
  }

  const give = createMutation(() => ({
    mutationFn: (answer: Partial<Schemas['ReviewAnswer']> & { action: Schemas['Action'] }) =>
      unwrap(api.POST('/api/v1/review/{id}/answer', {
        params: { path: { id } },
        body: { version: it!.version, message: note, works: [], cuts: [], fixes: [], ...answer },
      })),
    onSuccess: (_, answer) => {
      const from = id;
      const said = { hold: 'Question sent to the maker', release: 'Returned to review', approve: `Approved ${time(counts)}`, fixes: fixList.length > 1 ? `Asked for ${fixList.length} fixes` : 'Asked for a fix', decline: 'Waiting for a second person', agree: 'Not accepted', disagree: 'Back in the queue' }[answer.action];
      const after = filters.section === 'waiting' ? next : undefined;
      settle();
      toast(said, ['hold', 'release', 'disagree'].includes(answer.action) ? undefined : { label: 'Undo', run: () => undo.mutate(from) });
      goto(after ? `/review/${after.id}` : '/review');
    },
    onError: (error) => {
      if (error instanceof ApiError && error.code === 'changed') {
        toast('Submission changed. Read the latest version before deciding.');
        load.refetch();
      }
    },
  }));
  const undo = createMutation(() => ({
    mutationFn: (which: string) => unwrap(api.POST('/api/v1/review/{id}/undo', { params: { path: { id: which } } })),
    onSuccess: (_, which) => { settle(); toast('Taken back'); if (which !== id) goto(`/review/${which}`); },
    onError: (error) => toast(error.message),
  }));
  function settle() {
    client.invalidateQueries({ queryKey: keys.review });
    client.invalidateQueries({ queryKey: keys.me });
  }

  async function answer() {
    // Half typed time to take off would be lost, and a second person picks a button on purpose.
    if (!it || holding || give.isPending || it.state !== 'waiting' || (mode === 'approve' && cutting)) return;
    const tried = works.every((w) => w !== null) ? (works as boolean[]) : [];
    if (mode === 'approve') {
      if (untried || broken.length) {
        tab = 'Project';
        await tick();
        return document.getElementById('try')?.scrollIntoView({ block: 'center' });
      }
      if (!note.trim()) return;
      give.mutate({ action: 'approve', works: tried, cuts: cuts.map(({ minutes, why }) => ({ minutes, why })) });
    } else if (mode === 'fixes') {
      if (fixList.length) give.mutate({ action: 'fixes', works: tried, fixes: fixList });
    } else if (note.trim().length >= 10) give.mutate({ action: 'decline', works: tried });
  }

  // Keys for the things done on every project. Never while typing, or with a dialog's own keys.
  function key(event: KeyboardEvent) {
    if (!it || event.defaultPrevented || event.repeat || event.isComposing || holding) return;
    if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') return event.preventDefault(), answer();
    if (event.ctrlKey || event.metaKey || event.altKey || (event.target as HTMLElement).closest('input, textarea, select')) return;
    if (event.key === 'c') window.open(it.code_url, '_blank', 'noreferrer');
    else if (event.key === 'd') window.open(it.demo_url, '_blank', 'noreferrer');
    else if (event.key === 'w' && tab === 'Project' && it.state === 'waiting') works.forEach((w, i) => w === null && mark(i, true));
  }
</script>

<svelte:window onkeydown={key} />
<svelte:head><title>{it?.project_name ?? 'Review'} · Tandem</title></svelte:head>

{#snippet said(answer: Schemas['Answered'])}
  <div class="said">
    <p><strong>{answer.mine ? 'You' : (answer.by ?? 'Someone who left')}</strong> <span class="rule">{{ hold: 'asked for context', release: 'resolved the hold', approve: 'approved it', fixes: 'asked for fixes', decline: 'wouldn’t accept it', agree: 'agreed not to accept it', disagree: 'wanted another look' }[answer.action]} · Round {answer.round} · {utc(Date.parse(answer.at))}</span></p>
    {#if answer.detail.fixes.length}<ul class="dots">{#each answer.detail.fixes as fix, i (i)}<li>{fix}</li>{/each}</ul>{/if}
    {#if answer.detail.cuts.length}<ul class="dots">{#each answer.detail.cuts as c, i (i)}<li>{time(c.minutes * 60_000)} off: {c.why}</li>{/each}</ul>{/if}
    {#if answer.message && answer.action !== 'agree'}<p class="note">{answer.message}</p>{/if}
    {#if answer.detail.reply}<p class="note"><strong>Maker’s reply</strong> · {answer.detail.reply}</p>{/if}
  </div>
{/snippet}

<main class="view" id="main" tabindex="-1">
  <Problem error={load.error} retry={() => load.refetch()} />
  {#if it && !load.error}
    <header class="page-head">
      <div>
        <h1>{it.project_name}</h1>
        <p class="page-context">by {it.maker} · {it.program}
          {#if it.state === 'waiting' && (it.earlier || it.round > 1)}<span class="badge is-warn">{it.round > 1 ? KIND.fixes[0] : KIND.update[0]}</span>{/if}
        </p>
      </div>
      <div class="actions">
        <a class="pill" href={it.code_url} rel="noreferrer" target="_blank"><Icon name="branch" /> Code <kbd>C</kbd></a>
        <a class="pill" href={it.demo_url} rel="noreferrer" target="_blank"><Icon name="laptop" /> Demo <kbd>D</kbd></a>
      </div>
      <div class="actions">
        <a class="back" href="/review"><Icon name="back" size={16} />Review queue</a>
        {#if next}<a class="pill pill--primary" href="/review/{next.id}">Next <Icon name="forward" size={16} /></a>{/if}
      </div>
    </header>
    <div class="case">
      <div class="review-panel story">
        <div class="review-tabs" role="group" aria-label="Project details">
          {#each tabs as name (name)}
            <button type="button" aria-pressed={tab === name} onclick={() => tab = name}>{name}{#if name === 'History' && it.answers.length}<span class="badge is-quiet">{it.answers.length}</span>{:else if name === 'Investigation' && conflicts + asks}<span class="badge {conflicts ? 'is-bad' : 'is-warn'}">{conflicts + asks}</span>{/if}</button>
          {/each}
        </div>
        {#if tab === 'Project'}
          <div><p>{it.about}</p><p class="rule">Sent {on(it.sent_at)} · Round {it.round} · {it.maker} can see you opened this.</p></div>
          {#if it.earlier || it.round > 1}
            <section class="update open" aria-label="What changed">
              {#if it.earlier}
                <h2>New since {it.earlier.program}</h2>
                <p class="note">{it.whats_new}</p>
                <p class="rule">{approvedBefore(it.earlier)}. None of that time is in here.</p>
              {/if}
              {#if it.round > 1}
                <h2>What {it.maker} fixed</h2>
                <p class="note">{it.fix_note}</p>
              {/if}
            </section>
          {/if}
          <section class="open" id="try" aria-labelledby="try-it">
            <div class="card-head">
              <h2 id="try-it">Try it</h2>
              {#if it.state === 'waiting' && untried}<button type="button" class="pill" onclick={() => works.forEach((w, i) => w === null && mark(i, true))}>{broken.length ? 'Rest works' : 'All of it works'} <kbd>W</kbd></button>{/if}
            </div>
            <ul class="tries">
              {#each it.features as feature, i (i)}
                <li>
                  <span>{feature}</span>
                  {#if it.state === 'waiting'}
                    <span class="segmented" role="group" aria-label={feature}>
                      <button type="button" class="range-tab" aria-pressed={works[i] === true} onclick={() => mark(i, true)}>Works</button>
                      <button type="button" class="range-tab" aria-pressed={works[i] === false} onclick={() => mark(i, false)}>Doesn’t</button>
                    </span>
                  {/if}
                </li>
              {/each}
            </ul>
          </section>

          <section class="open">
            <div class="card-head"><h2>Counted time</h2><strong>{time(it.total_ms)}</strong></div>
            {#if it.days}
              <Meter of={it.total_ms} zones={[{ kind: 'you', value: sum.you }, { kind: 'with', value: sum.with }]} />
              <div class="legend"><span class="key">{time(sum.you)} {it.maker}</span><span class="key key--tandem">{time(sum.with)} with an agent</span></div>
              {#if sum.alone}<p class="rule">{time(sum.alone)} of agent-only time excluded.</p>{/if}
            {:else}<p class="rule">Daily detail removed by the maker.</p>{/if}
          </section>
        {:else if tab === 'Time'}
          {#if it.days}
            <TimeSent days={it.days} who={it.maker} />
            <details>
              <summary>Daily breakdown in UTC</summary>
              <table>
                <thead><tr><th>Date</th><th>Solo</th><th>With agent</th><th>Excluded agent</th></tr></thead>
                <tbody>{#each it.days as d (d.date)}<tr><td>{d.date}</td><td>{time(d.you_ms)}</td><td>{time(d.with_ms)}</td><td>{time(d.alone_ms)}</td></tr>{/each}</tbody>
              </table>
            </details>
          {:else}<p>Daily detail removed by the maker.</p>{/if}
        {:else if tab === 'Investigation'}
          <Investigation {it} {check} {cuttable} refresh={() => load.refetch()} ask={it.state === 'waiting' ? ask : undefined} cut={it.state === 'waiting' ? cutFor : undefined} />
        {:else}
          <section class="open">
            <h2>Review history</h2>
            {#each it.answers as a, i (i)}{@render said(a)}{:else}<p class="rule">No decisions yet.</p>{/each}
            <p class="rule">Current submission · {utc(Date.parse(it.sent_at))}</p>
          </section>
        {/if}
      </div>

      <aside class="review-panel answer" aria-label="Your answer">
        <h2>{holding ? 'Pause review' : 'Decision'}</h2>
        {#if it.state === 'waiting' && holding}
          <label class="field">Question for {it.maker}<textarea class="input" id="question" bind:value={question} maxlength="2000" placeholder="Describe the evidence, dates and what would clarify it."></textarea></label>
          <p class="rule">Use at least 20 characters. Include the specific discrepancy and what would clarify it.</p>
          <p class="rule">The maker sees this immediately and can reply. Another reviewer must resolve it. No hours change.</p>
          <button type="button" class="pill pill--primary" disabled={give.isPending || question.trim().length < 20} onclick={() => give.mutate({ action: 'hold', message: question })}>Send question and hold</button>
          <button type="button" class="pill" disabled={give.isPending} onclick={() => holding = false}>Cancel</button>
        {:else if it.state === 'waiting'}
          {#if last?.action === 'release'}<p class="rule">Hold resolved · {last.message}</p>{/if}
          <Segmented bind:value={mode} label="Answer" options={[{ value: 'approve', label: 'Approve' }, { value: 'fixes', label: 'Fixes' }, { value: 'decline', label: 'Don’t accept' }]} />
          {#if mode === 'approve'}
            <p class="big">{time(counts)}</p>
            {#if conflicts && tab !== 'Investigation'}<button type="button" class="text-button cut" onclick={() => (tab = 'Investigation')}>{conflicts === 1 ? 'Something doesn’t add up' : `${conflicts} things don’t add up`}</button>{/if}
            {#if cuts.length}
              <dl class="figures cuts">
                <div><dt>Sent</dt><dd>{time(it.total_ms)}</dd></div>
                {#each cuts as c, i (i)}
                  <div><dt>{c.why}</dt><dd>−{time(c.minutes * 60_000)} <button type="button" class="text-button" aria-label="Put {time(c.minutes * 60_000)} back" onclick={() => cuts.splice(i, 1)}>Undo</button></dd></div>
                {/each}
              </dl>
            {/if}
            {#if cutting}
              <form class="cutting" onsubmit={cut}>
                <!-- svelte-ignore a11y_autofocus -->
                <label class="field">Minutes to take off<input class="input" type="number" inputmode="numeric" min="1" max={Math.max(1, Math.floor(counts / 60_000) - 1)} bind:value={minutes} required autofocus /></label>
                <label class="field">Why? {it.maker} reads this<input class="input" bind:value={why} required minlength="5" maxlength="300" /></label>
                <div class="pair"><button type="button" class="pill" onclick={() => (cutting = false)}>Cancel</button><button type="submit" class="pill">Take it off</button></div>
              </form>
            {:else if cuts.length < 10 && counts >= 120_000}
              <button type="button" class="text-button cut" onclick={() => (cutting = true)}>Take some time off</button>
            {/if}
            <label class="field">Note to {it.maker}<textarea class="input" bind:value={note} maxlength="2000" placeholder="What did you like?"></textarea></label>
            {#if untried || broken.length}
              <button type="button" class="pill pill--primary" onclick={answer}>{untried ? `${count(untried, 'thing')} left to try` : 'Something doesn’t work'}</button>
            {:else}
              <button type="button" class="pill pill--primary" disabled={give.isPending || !note.trim() || cutting} onclick={answer}>{note.trim() ? `Approve ${time(counts)}` : 'Write a note first'} {#if note.trim()}<kbd>Ctrl ↵</kbd>{/if}</button>
            {/if}
          {:else if mode === 'fixes'}
            <fieldset class="field">
              <legend>What should change?</legend>
              {#each fixes as _, i (i)}<input class="input" aria-label="Fix {i + 1}" bind:value={fixes[i]} maxlength="200" />{/each}
              {#if fixes.length < 8 && fixes.at(-1)?.trim()}<button type="button" class="text-button cut" onclick={() => fixes.push('')}>Add another</button>{/if}
            </fieldset>
            <label class="field">Note to {it.maker}<textarea class="input" bind:value={note} maxlength="2000" placeholder="Optional"></textarea></label>
            <button type="button" class="pill pill--primary" disabled={give.isPending || !fixList.length} onclick={answer}>Ask for {fixList.length > 1 ? `${fixList.length} fixes` : 'a fix'} <kbd>Ctrl ↵</kbd></button>
          {:else}
            <label class="field">Why not?<textarea class="input" bind:value={note} maxlength="2000" placeholder="{it.maker} reads this if someone else agrees"></textarea></label>
            <p class="rule">A second person has to agree. {it.maker} isn’t told before that.</p>
            <button type="button" class="pill pill--primary" disabled={give.isPending || note.trim().length < 10} onclick={answer}>Ask a second person <kbd>Ctrl ↵</kbd></button>
          {/if}
          <button type="button" class="pill" disabled={give.isPending} onclick={() => { tab = 'Investigation'; holding = true; }}>Put on hold</button>
        {:else}
          <div><span class="badge {STATE[it.state]?.[1]}">{STATE[it.state]?.[0] ?? it.state}</span></div>
          {#if it.counted_ms}<p class="big">{time(it.counted_ms)}</p>{/if}
          {#if last}{@render said(last)}{/if}
          {#if it.state === 'held' && last}
            {#if last.mine}
              <p class="rule">A different reviewer must resolve your question.</p>
            {:else}
              {#if !last.detail.reply}<p class="rule">The maker hasn’t replied yet.</p>{/if}
              <label class="field">Resolution for {it.maker}<textarea class="input" bind:value={note} maxlength="2000" placeholder="What did you verify?"></textarea></label>
              <p class="rule">Write at least 20 characters. The maker sees your explanation immediately. A decision still needs a separate review.</p>
              <button type="button" class="pill pill--primary" disabled={give.isPending || note.trim().length < 20} onclick={() => give.mutate({ action: 'release' })}>Resolve and return to review</button>
            {/if}
          {:else if it.state === 'second' && last && !last.mine}
            <button type="button" class="pill pill--primary" disabled={give.isPending} onclick={() => give.mutate({ action: 'agree', message: '' })}>Agree, don’t accept it</button>
            <label class="field">Or say why it should get another look<textarea class="input" bind:value={note} maxlength="2000"></textarea></label>
            <button type="button" class="pill" disabled={give.isPending || !note.trim()} onclick={() => give.mutate({ action: 'disagree' })}>Put it back in the queue</button>
          {:else if it.state === 'second'}
            <p class="rule">Someone else has to agree. {it.maker} hasn’t been told.</p>
          {/if}
          {#if it.can_undo}
            <button type="button" class="pill" disabled={undo.isPending} onclick={() => undo.mutate(id)}>Take my answer back</button>
            {#if it.state !== 'second'}<p class="rule">{it.maker} is told five minutes after you answer.</p>{/if}
          {/if}
        {/if}
        <Problem error={give.error} />
      </aside>
    </div>
  {:else if !load.error}
    <Skeleton height="3rem" width="16rem" /><Skeleton height="18rem" index={1} />
  {/if}
</main>

<style>
  .back { display: inline-flex; align-items: center; gap: .3rem; min-height: 40px; color: var(--muted); font-weight: 600; text-decoration: none; }
  .case { display: grid; grid-template-columns: minmax(0, 1fr) 21rem; gap: 1.25rem; align-items: start; }
  .story { display: grid; grid-template-columns: minmax(0, 1fr); padding: .35rem 1.4rem 1.4rem; gap: 1.4rem; }
  .page-context { column-gap: .6rem; }
  .page-head { overflow-wrap: anywhere; }
  .page-head .actions { justify-content: start; }
  .update { padding: 1rem; background: var(--ground); border-radius: 10px; }
  .story p + p { margin-top: .45rem; }
  .story :global(.meter) { height: .8rem; margin-bottom: .65rem; }
  .answer :global(.range-tab[data-state='checked']) { background: var(--brand); color: var(--on-light); }
  .answer :global(.range-tab) { padding-inline: .45rem; }
  .answer .big { font-size: 2.6rem; }
  .answer textarea { min-height: 7rem; }
  .answer h2 { margin: 0; }
  summary { cursor: pointer; font-weight: 600; }
  table { width: 100%; table-layout: fixed; font-size: .88rem; margin-block-start: .7rem; font-variant-numeric: tabular-nums; }
  th, td { padding: .5rem .2rem; text-align: end; border-block-end: 1px solid var(--line); }
  th:first-child, td:first-child { text-align: start; }
  .open > * + * { margin-block-start: .8rem; }
  .note { white-space: pre-line; overflow-wrap: anywhere; }
  .tries li { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: .5rem 1.5rem; min-height: 3.6rem; padding-block: .6rem; border-block-end: 1px solid var(--line); overflow-wrap: anywhere; }
  .answer { position: sticky; top: 1.6rem; display: grid; grid-template-columns: minmax(0, 1fr); gap: 1rem; max-height: calc(100dvh - 3.2rem); overflow-y: auto; padding: 1.4rem; }
  .answer > :global(* + *) { margin-block-start: 0; }
  .answer > :global(.range-tabs) { width: 100%; }
  .answer .cuts dt { overflow-wrap: anywhere; }
  .answer .cuts dd { flex: none; }
  .answer .cuts .text-button { min-height: 0; margin-inline-start: .4rem; font-size: .875rem; }
  .cut { justify-self: start; min-height: 0; padding-block: .2rem; }
  .cutting { display: grid; gap: .8rem; padding: 1rem; border-radius: 14px; background: var(--ground); }
  .cutting .input { background: var(--card); }
  .pair { display: grid; grid-template-columns: 1fr 1fr; gap: .5rem; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; gap: .5rem; }
  legend { margin-block-end: .4rem; padding: 0; }
  .said + .said { padding-block-start: .8rem; border-block-start: 1px solid var(--line); }
  .said > * + * { margin-block-start: .35rem; }
  .dots { display: grid; gap: .2rem; padding-inline-start: 1.2rem; list-style: disc; }
  @media (max-width: 68rem) {
    .case { grid-template-columns: minmax(0, 1fr); }
    .answer { position: static; max-height: none; }
  }
  @media (max-width: 35rem) {
    .story, .answer { padding: 1rem; }
    .story { padding-top: .2rem; }
    .tries li { grid-template-columns: minmax(0, 1fr); }
    .answer :global(.range-tab) { font-size: .8rem; }
    .story .review-tabs { gap: 0 .6rem; }
  }
</style>
