<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import Icon from '#lib/components/Icon.svelte';
  import Meter from '#lib/components/Meter.svelte';
  import { me as meQuery, programs as programsQuery, queue as queueQuery } from '#lib/queries.ts';
  import { count, KIND, on, STATE, time, waited } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { getFilters, matches, sections } from './desk.ts';

  const member = createQuery(meQuery);
  const programs = createQuery(programsQuery);
  const queue = createQuery(() => ({ ...queueQuery(), refetchInterval: 60_000 }));
  const mine = $derived((programs.data ?? []).filter((p) => p.role));
  const runs = $derived(!!member.data?.operator || mine.some((p) => p.role === 'lead'));
  const filters = getFilters();
  const lists = Object.keys(sections) as (keyof typeof sections)[];
  const items = $derived(matches(queue.data, filters));
  const done = $derived(filters.section === 'answered');
  const filtered = $derived(!!filters.program || !!filters.search);
  const longest = $derived(Math.max(1, ...items.map((item) => item.total_ms)));
  const hints = {
    waiting: 'Select a project to try its features and review the hours.',
    held: 'Paused for a question. A different reviewer must resolve it.',
    proposed: 'You proposed declining these projects. Another reviewer must decide.',
    answered: 'The last 30 decisions across your programs.',
  };
</script>

<svelte:head><title>Review · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <header class="page-head">
    <h1>Review queue</h1>
    <div class="actions">
      {#if runs}<a class="pill" href="/review/programs">Programs</a>{/if}
      {#if items.length && filters.section === 'waiting'}<a class="pill pill--primary" href="/review/{items[0].id}">Review next <Icon name="forward" size={16} /></a>{/if}
    </div>
  </header>
  <Problem error={queue.error} retry={() => queue.refetch()} />
  {#if queue.data}
    <div class="review-tabs" role="group" aria-label="Review queues">
      {#each lists as list (list)}
        <button type="button" aria-pressed={filters.section === list} onclick={() => filters.section = list}>
          {sections[list]} <span class="badge {list === 'held' && queue.data[list].length ? 'is-warn' : 'is-quiet'}">{queue.data[list].length}</span>
        </button>
      {/each}
    </div>
    <section class="review-panel" aria-label={sections[filters.section]}>
      <div class="queue-tools">
        <input type="search" class="input" aria-label="Search queue" placeholder="Search projects or makers" bind:value={filters.search} />
        {#if mine.length > 1 || filters.program}
          <Select label="Program" bind:value={filters.program} options={[{value: '', label: 'All programs'}, ...mine.map(p => ({value:p.slug, label:p.name}))]} />
        {/if}
        <Select label="Sort by" bind:value={filters.order} options={[{ value: 'queue', label: done ? 'Latest first' : 'Oldest first' }, { value: 'hours', label: 'Most time' }, { value: 'name', label: 'Project A to Z' }]} />
      </div>
      <div class="caption rule"><span>{hints[filters.section]}</span><span aria-live="polite">{count(items.length, 'project')}</span></div>
      {#if items.length}
        <div class="columns heading" aria-hidden="true"><span>Project / maker</span><span>Details</span><span>{done ? 'Time' : 'Submitted time'}</span><span>{done ? 'Decision' : 'Waiting'}</span></div>
        <ul aria-label={sections[filters.section]}>
          {#each items as item (item.id)}
            {@const [label, tone] = filters.section === 'waiting' || filters.section === 'held' ? KIND[item.kind] ?? KIND.first : STATE[item.state] ?? STATE.waiting}
            <li><a class="columns" href="/review/{item.id}">
              <span class="who"><strong>{item.project_name}</strong><small>{item.maker} · {item.program}</small></span>
              <span class="what"><span class="badge {tone}">{label}</span> {item.about}</span>
              <span class="hrs">{time(item.counted_ms ?? item.total_ms)}
                {#if item.counted_ms && item.counted_ms < item.total_ms}<small>of {time(item.total_ms)}</small>
                {:else if !done}<Meter of={longest} zones={item.with_ms == null ? [{ kind: 'plain', value: item.total_ms }] : [{ kind: 'you', value: item.total_ms - item.with_ms }, { kind: 'with', value: item.with_ms }]} />{/if}
              </span>
              <span class="wait">{done ? on(item.decided_at ?? item.sent_at) : waited(item.sent_at)} <Icon name="forward" size={16}/></span>
            </a></li>
          {/each}
        </ul>
      {:else}
        <div class="empty">
          {#if filtered}
            <p>No matches in this queue.</p>
            <button type="button" class="pill" onclick={() => { filters.program = ''; filters.search = ''; }}>Clear filters</button>
          {:else if programs.data && !mine.length}<p>A program lead can add you as a reviewer by your handle.</p>
          {:else}<p>No projects in this queue.</p>{/if}
        </div>
      {/if}
    </section>
  {:else if !queue.error}
    {#each [0, 1, 2] as i (i)}<Skeleton height="4.6rem" index={i} />{/each}
  {/if}
</main>

<style>
  .queue-tools, .caption { display: flex; flex-wrap: wrap; align-items: center; gap: .65rem; padding: 1.1rem; }
  .queue-tools input { flex: 1 1 15rem; }
  .queue-tools :global(.select-trigger) { flex: 0 1 11rem; }
  .caption { justify-content: space-between; padding-top: 0; }
  .columns { display: grid; grid-template-columns: minmax(0, 1.1fr) minmax(0, 1.8fr) minmax(7rem,.85fr) 6rem; gap: .45rem 1.35rem; align-items: center; padding: 1rem 1.1rem; text-decoration: none; border-top: 1px solid var(--line); }
  .heading { padding-block: .65rem; background: var(--ground); color: var(--muted); font-size: .85rem; font-weight: 600; }
  .heading span:last-child { text-align: right; }
  .who strong, small { display: block; }
  .who strong { font-size: 1.06rem; font-weight: 600; }
  small, .what, .wait { color: var(--muted); font-size: .9rem; }
  .what { display: -webkit-box; overflow: hidden; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; }
  .what .badge { margin-inline-end: .3rem; }
  .hrs { font-weight: 600; font-variant-numeric: tabular-nums; }
  .hrs small { font-weight: 400; }
  .hrs :global(.meter) { margin-block-start: .35rem; }
  .wait { display: flex; justify-content: end; align-items: center; gap: .3rem; white-space: nowrap; }
  .empty { display: grid; gap: 1rem; padding: 3rem 1rem; justify-items: center; border-top: 1px solid var(--line); }
  li:last-child a { border-radius: 0 0 15px 15px; }
  a.columns:hover, a.columns:focus-visible { background: var(--shell); }
  @media (max-width: 64rem) {
    .columns { grid-template-columns: minmax(0, 1fr) auto; }
    .heading { display: none; }
    .wait { grid-area: 1 / 2; align-self: start; }
    .what { grid-column: 1 / -1; }
    .hrs { grid-column: 1 / -1; display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: center; gap: .8rem; }
    .hrs :global(.meter) { margin: 0; }
  }
  @media (max-width: 35rem) {
    .queue-tools :global(.select-trigger) { flex: 1 1 8rem; }
    .review-tabs { display: grid; grid-template-columns: auto auto; justify-content: space-between; }
  }
</style>
