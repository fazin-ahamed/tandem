<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { duration, monthDay, sourceName, spokenDuration } from '#lib/format.ts';
  import { delegatedFigure, experimentalCard } from '#lib/experimental.ts';
  import { keys } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Segmented from '#lib/ui/Segmented.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Switch from '#lib/ui/Switch.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const id = $derived(page.params.id ?? '');
  // Four views, one at a time, each reading only what it shows.
  const TABS = [
    ['overview', 'Overview'],
    ['activity', 'Activity'],
    ['measurement', 'Measurement'],
    ['manage', 'Manage'],
  ] as const;
  const tab = $derived(TABS.find(([key]) => key === page.url.searchParams.get('tab'))?.[0] ?? 'overview');
  // Experiments replay a whole history, so they run only when asked for.
  let wanted = $state(false);
  let range = $state<'7' | '30' | '90' | '365'>('30');
  // The window ends now; its start is fixed per range so refetches ask about the same thing.
  const window = $derived.by(() => {
    const to = new Date();
    to.setUTCHours(24, 0, 0, 0);
    const from = new Date(to.getTime() - Number(range) * 86_400_000);
    return { from: from.toISOString(), to: to.toISOString() };
  });
  const params = $derived({ path: { id }, query: window });

  const project = createQuery(() => ({ queryKey: [...keys.projects, id], queryFn: () => unwrap(api.GET('/api/v1/projects/{id}', { params: { path: { id } } })) }));
  const time = createQuery(() => ({ queryKey: ['time', id, window], enabled: tab === 'overview' || tab === 'measurement', queryFn: () => unwrap(api.GET('/api/v1/projects/{id}/time', { params })) }));
  const days = createQuery(() => ({ queryKey: ['days', id, window], enabled: tab === 'overview' || tab === 'activity', queryFn: () => unwrap(api.GET('/api/v1/projects/{id}/days', { params })) }));
  const evidence = createQuery(() => ({ queryKey: ['evidence', id, window], enabled: tab === 'measurement', queryFn: () => unwrap(api.GET('/api/v1/projects/{id}/evidence', { params })) }));
  const analytics = createQuery(() => ({ queryKey: ['analytics', id, window], enabled: tab === 'overview' || tab === 'measurement', queryFn: () => unwrap(api.GET('/api/v1/projects/{id}/analytics', { params })) }));
  // Session-only, and a refusal is the normal answer for a member with no shadow pass yet, so a failure hides the
  // card instead of reporting a problem about a figure nobody asked for.
  const experimental = createQuery(() => ({ queryKey: ['experimental', id, window], retry: false, enabled: wanted && tab === 'measurement', queryFn: () => unwrap(api.GET('/api/v1/experimental/time', { params: { query: { ...window, project: id } } })) }));
  const card = $derived(experimentalCard(experimental.data));
  const learned = $derived(delegatedFigure(experimental.data));
  const calibrated = $derived.by(() => {
    const read = experimental.data;
    return read?.label === 'experimental' && !read.official && !read.usable_for_programs && read.learned?.release.learned_model
      ? read.calibrated_time : null;
  });

  const client = useQueryClient();
  const update = createMutation(() => ({
    mutationFn: (body: Schemas['ProjectPatch']) => unwrap(api.PATCH('/api/v1/projects/{id}', { params: { path: { id } }, body })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.projects });
      editing = false;
      toast('Saved');
    },
  }));
  let editing = $state(false);
  let name = $state('');
  let repo = $state('');
  function edit() {
    name = project.data?.name ?? '';
    repo = project.data?.repo_url ?? '';
    update.reset();
    editing = true;
  }

  let saved = $state<Schemas['Measurement'] | null>(null);
  const pin = createMutation(() => ({
    mutationFn: () => {
      const figure = time.data!;
      return unwrap(
        api.POST('/api/v1/measurements', {
          body: { project_id: id, from: figure.from, to: figure.to, expected_revision: figure.revision },
        }),
      );
    },
    onSuccess: (result) => (saved = result),
    // A newer revision arrived while the page was open: show it before pinning.
    onError: () => client.invalidateQueries({ queryKey: ['time', id] }),
  }));

  const STATUS: Record<string, [string, string, string]> = {
    supported: ['Well supported', 'is-good', 'The records cover this time well.'],
    limited: ['Limited records', 'is-warn', 'Some of this rests on thinner records.'],
    inconsistent: ['Records disagree', 'is-bad', 'Some records contradict each other, so they weren’t counted.'],
    unavailable: ['No records', 'is-quiet', 'Nothing usable was recorded in this range.'],
  };
  const status = $derived(STATUS[time.data?.status ?? 'unavailable'] ?? STATUS.unavailable);
  const longest = $derived(Math.max(1, ...(days.data?.days ?? []).map((d) => d.total_seconds)));
  const bars = $derived.by(() => {
    const byDate = new Map((days.data?.days ?? []).map((d) => [d.date, d]));
    return Array.from({ length: Number(range) }, (_, i) => {
      const date = new Date(new Date(window.from).getTime() + i * 86_400_000).toISOString().slice(0, 10);
      const day = byDate.get(date);
      return { date, direct: day?.direct_seconds ?? 0, total: day?.total_seconds ?? 0 };
    });
  });
  const label = (iso: string) => monthDay.format(new Date(`${iso.slice(0, 10)}T12:00:00Z`));
</script>

<svelte:head><title>{project.data?.name ?? 'Project'} · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <div class="title-row">
    <h1>{project.data?.name ?? 'Project'}</h1>
    {#if tab !== 'manage'}
      <Segmented bind:value={range} label="Date range" options={[{ value: '7', label: '7 days' }, { value: '30', label: '30 days' }, { value: '90', label: '90 days' }, { value: '365', label: 'Year' }]} />
    {/if}
  </div>
  <nav class="tab-row" aria-label="Project views">
    {#each TABS as [key, name] (key)}
      <a href={key === 'overview' ? `/projects/${id}` : `/projects/${id}?tab=${key}`} aria-current={tab === key ? 'page' : undefined} data-sveltekit-reset="false">{name}</a>
    {/each}
  </nav>
  <Problem error={project.error ?? time.error} retry={() => time.refetch()} />

  {#if tab === 'overview'}
    <section class="card panel" aria-label="Counted time">
      <div class="card-head">
        <div>
          {#if time.data}
            <p class="big">{time.data.total_seconds === null || time.data.total_seconds === undefined ? 'No records' : duration(time.data.total_seconds)}</p>
            <p class="rule">Counted {label(time.data.from)} to {label(new Date(new Date(time.data.to).getTime() - 1).toISOString())} (UTC days){time.data.provisional ? '. New activity is being counted.' : ''}</p>
          {:else}
            <Skeleton height="3rem" width="12rem" />
          {/if}
        </div>
        {#if time.data}<span class="badge {status[1]}" title={status[2]}>{status[0]}</span>{/if}
      </div>
      {#if days.data}
        <figure aria-label="Counted time per day">
          <div class="bars" aria-hidden="true" style:--count={bars.length}>
            {#each bars as bar (bar.date)}
              <span class="bar" title="{label(bar.date)}: {duration(bar.total)} counted, {duration(bar.direct)} from your input">
                <i style:height="{(bar.total / longest) * 100}%"><b style:height="{bar.total ? (bar.direct / bar.total) * 100 : 0}%"></b></i>
              </span>
            {/each}
          </div>
          <ul class="sr-only">
            {#each bars.filter((bar) => bar.total > 0) as bar (bar.date)}
              <li>{label(bar.date)}: {spokenDuration(bar.total)} counted, {spokenDuration(bar.direct)} from your input</li>
            {/each}
          </ul>
          <figcaption class="legend mt-2"><span class="key">From your input</span><span class="key key--inferred">Estimated</span></figcaption>
        </figure>
      {/if}
    </section>

    <section class="card panel" aria-labelledby="agents">
      <h2 id="agents">Agent execution observed</h2>
      {#if analytics.data}
        {#if analytics.data.agent_wall_seconds}
          <p><strong>{duration(analytics.data.agent_wall_seconds)}</strong> of agent runtime, <strong>{duration(analytics.data.alongside_agent_seconds)}</strong> of your counted time alongside it. They overlap, so they don’t add up. Time your agent ran without you isn’t part of your counted time.</p>
          {@const named = analytics.data.harnesses.some((harness) => harness.model)}
          <ul class="rows">
            {#each [...analytics.data.harnesses].sort((a, b) => b.seconds - a.seconds) as harness (`${harness.harness}:${harness.model}`)}
              <li><span><b>{sourceName(harness.harness)}</b><small>{named ? `${harness.model ?? 'model not reported'} · ` : ''}{harness.runs} {harness.runs === 1 ? 'run' : 'runs'}</small></span><span>{duration(harness.seconds)}</span></li>
            {/each}
          </ul>
        {:else}
          <p>No agent runs in this range.</p>
        {/if}
      {:else}
        <Skeleton height="4rem" />
      {/if}
    </section>
  {:else if tab === 'activity'}
    <section class="card panel" aria-labelledby="by-day">
      <h2 id="by-day">Day by day</h2>
      <Problem error={days.error} retry={() => days.refetch()} />
      {#if !days.data}
        {#if !days.error}<Skeleton height="6rem" />{/if}
      {:else if bars.some((bar) => bar.total)}
        <ul class="rows">
          {#each bars.filter((bar) => bar.total).reverse() as bar (bar.date)}
            <li>
              <span><b>{label(bar.date)}</b><small>{duration(bar.direct)} from your input, {duration(bar.total - bar.direct)} estimated</small></span>
              <span class="sessions-time">{duration(bar.total)}</span>
            </li>
          {/each}
        </ul>
        <p class="rule">Days are UTC. <a href="/sessions">See each day on your own clock</a></p>
      {:else}
        <p>Nothing counted in this range.</p>
      {/if}
    </section>
  {:else if tab === 'measurement'}
    <section class="card panel" aria-labelledby="why">
      <h2 id="why">Why it counts</h2>
      {#if evidence.data}
        {#if evidence.data.credit.length}
          <ul class="reasons">
            {#each evidence.data.credit as reason (reason.code)}
              <li><span><strong>{reason.explanation || reason.code}</strong></span><span>{duration(reason.seconds)}</span></li>
            {/each}
          </ul>
        {:else}
          <p>Nothing counted in this range.</p>
        {/if}
        {#if evidence.data.reasons.length}
          <h3>What limits it</h3>
          <ul class="reasons">{#each evidence.data.reasons as reason (reason.code)}<li><span>{reason.explanation || reason.code}</span><span></span></li>{/each}</ul>
        {/if}
        {#if evidence.data.sources.length}<p>Reported by {evidence.data.sources.map(sourceName).join(', ')}.</p>{/if}
      {:else if evidence.error}
        <Problem error={evidence.error} />
      {:else}
        <Skeleton height="4rem" />
      {/if}
    </section>

    <section class="card panel" aria-labelledby="save">
      <h2 id="save">Pin this figure</h2>
      <p>Saving keeps today’s figure for this range exactly as it is, even if later activity changes the count.</p>
      <button type="button" class="pill" disabled={!time.data || pin.isPending || time.data.total_seconds === null} onclick={() => pin.mutate()}>Save this figure</button>
      <Problem error={pin.error} />
      {#if saved}
        <div class="stack-form">
          <p>Saved {duration(saved.total_seconds ?? 0)} at {saved.revision}. Later activity won’t change this record. It lasts until {label(saved.expires_at)}.</p>
          <Copy label="measurement ID" text={saved.id} />
        </div>
      {/if}
    </section>

    {#if analytics.data?.proposal && analytics.data.proposal.delegated_seconds + analytics.data.proposal.pending_runs > 0}
      {@const proposal = analytics.data.proposal}
      <section class="card panel stat--solo" aria-labelledby="proposal">
        <h2 id="proposal">Proposed: directed agent work</h2>
        <p>Under a delegation policy still being studied, this range would count <strong>{duration(proposal.total_seconds)}</strong>, including <strong>{duration(proposal.delegated_seconds)}</strong> of agent work you directed and checked.</p>
        {#if proposal.pending_runs}<p>{proposal.pending_runs} directed {proposal.pending_runs === 1 ? 'run is' : 'runs are'} waiting for you to check the result.</p>{/if}
        <p>It isn’t published. Only you see it, and apps never receive it.</p>
      </section>
    {/if}

    {#if calibrated}
      {@const fit = calibrated}
      <section class="card panel" aria-labelledby="calibrated">
        <h2 id="calibrated">Experimental time calibration</h2>
        <p>The shared model estimates <strong>{duration(fit.adjusted_ms / 1000)}</strong> of your work. The original estimate was {duration(fit.original_ms / 1000)}.</p>
        <p class="rule">Across {fit.test_windows} reviewed windows from held-out members, average error fell from {Math.round(fit.original_error_ms / 1000)}s to {Math.round(fit.calibrated_error_ms / 1000)}s per ten minutes. Your counted time stays the same.</p>
        <a href="/settings?section=learning">Review your time</a>
      </section>
    {/if}
    {#if learned}
      <section class="card panel stat--solo" aria-labelledby="model-figure">
        <h2 id="model-figure">Experimental model</h2>
        <p>
          A model reads this range as <strong>{duration(learned.total_milliseconds / 1000)}</strong>:
          {duration(learned.human_milliseconds / 1000)} of your own work and {duration(learned.delegated_milliseconds / 1000)} of agent
          work you directed and checked. It reads records since {new Date(learned.covered_from).toLocaleDateString()}.
          {#if learned.partial}Only the newest records are read, so earlier time is missing.{/if}
        </p>
        {#if learned.synthetic_model}<p>This model was trained on made-up data or one person’s own labels. The number shows that the system runs, not how long you worked.</p>{/if}
        <p class="rule">{experimental.data?.notice}</p>
      </section>
    {/if}

    {#if card}
      <section class="card panel stat--solo" aria-labelledby="experimental">
        <h2 id="experimental">Experimental</h2>
        <p>
          Weighting quiet thinking and checked agent work, this range comes to
          <strong>{duration(card.total_milliseconds / 1000)}</strong>: {duration(card.counted_milliseconds / 1000)} counted,
          {duration(card.quiet_milliseconds / 1000)} quiet thinking and {duration(card.delegated_milliseconds / 1000)} of agent work you
          directed and checked.
        </p>
        {#if card.pending_milliseconds}<p>{duration(card.pending_milliseconds / 1000)} of agent work is waiting for you to check it.</p>{/if}
        <p>The weights are hand-set guesses ({card.method}), not yet tested against anyone’s real work. It reads records since {new Date(card.covered_from).toLocaleDateString()}.{#if card.partial} Only the newest records are read, so earlier time is missing.{/if}</p>
        <p class="rule">{experimental.data?.notice}</p>
      </section>
    {/if}
    {#if !wanted}
      <section class="card panel" aria-labelledby="experiments">
        <h2 id="experiments">Experimental estimates</h2>
        <p>Other ways of reading the same records, still being tested. They never change your counted time, and no app receives them. Working them out reads your retained history, so it runs only when you ask.</p>
        <button type="button" class="pill" onclick={() => (wanted = true)}>Work them out</button>
      </section>
    {:else if experimental.isFetching && !experimental.data}
      <Skeleton height="6rem" />
    {:else if !card && !learned && !calibrated}
      <section class="card panel"><p role="status">There is no experimental estimate for this range.</p></section>
    {/if}
  {:else}
    <section class="card panel" aria-labelledby="settings">
      <h2 id="settings">Project settings</h2>
      {#if project.data}
        {#if project.data.repo_url}<p><a href={project.data.repo_url} rel="noreferrer" target="_blank">{project.data.repo_url.replace('https://', '')}</a></p>{/if}
        <Switch label="Show on your public profile" hint="Only the name, never time or dates." checked={project.data.public} disabled={update.isPending} onchange={(value) => update.mutate({ public: value })} />
        <Switch label="Archived" hint="Hidden from quiet weeks. Time still counts." checked={project.data.archived} disabled={update.isPending} onchange={(value) => update.mutate({ archived: value })} />
        <button type="button" class="pill" onclick={edit}>Rename or link a repository</button>
        <p class="rule">Project ID <span class="code">{project.data.id}</span></p>
      {/if}
      {#if !editing}<Problem error={update.error} />{/if}
    </section>
  {/if}
</main>

<Dialog bind:open={editing} title="Rename or link a repository">
  <form
    class="stack-form"
    onsubmit={(event) => {
      event.preventDefault();
      // Only a changed link is sent: a link the owner sends counts as managed by hand, even when unchanged.
      const link = repo.trim();
      update.mutate({ name, ...(link !== (project.data?.repo_url ?? '') ? { repo_url: link } : {}) });
    }}
  >
    <label class="field">Name<input class="input" bind:value={name} required maxlength="80" /></label>
    <label class="field">Repository link <small>Optional, https</small><input class="input" bind:value={repo} type="url" maxlength="200" placeholder="https://github.com/you/project" /></label>
    <Problem error={update.error} />
    <div class="actions">
      <button type="button" class="pill" onclick={() => (editing = false)}>Cancel</button>
      <button type="submit" class="pill pill--primary" disabled={update.isPending}>Save</button>
    </div>
  </form>
</Dialog>

<style>
  .bars { display: grid; grid-template-columns: repeat(var(--count), minmax(0, 1fr)); align-items: end; gap: clamp(0px, 0.35vw, 4px); height: 9rem; margin-top: 0.5rem; }
  .bar { display: flex; align-items: flex-end; height: 100%; border-radius: 4px; background: #eef1f9; }
  .bar i { display: flex; flex-direction: column-reverse; width: 100%; border-radius: 4px; background: var(--brand-pale); overflow: hidden; }
  .bar b { display: block; width: 100%; background: var(--brand); }
</style>
