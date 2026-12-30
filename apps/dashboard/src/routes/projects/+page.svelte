<!-- SPDX-License-Identifier: AGPL-3.0-only
     Projects: the week day by day, then the ones with nothing this week. -->
<script lang="ts">
  import { duration } from '#lib/format.ts';
  import ProjectGrid from '#lib/components/ProjectGrid.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { createQuery } from '@tanstack/svelte-query';
  import { programs as programsQuery, sent as sentQuery } from '#lib/queries.ts';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';

  const data = weekData();
  const { projects, overview } = data;
  // Only worth a button once there is a program to send to, or something was sent.
  const programs = createQuery(programsQuery);
  const sent = createQuery(sentQuery);
  const sending = $derived(!!sent.data?.length || !!programs.data?.some((p) => p.open));
  let find = $state('');
  let order = $state<'time' | 'name'>('time');
  const matches = (name: string, repo = '') => `${name} ${repo}`.toLowerCase().includes(find.trim().toLowerCase());
  const repos = $derived(new Map((projects.data ?? []).map((p) => [p.id, p.repo_url])));
  // Rows arrive with the most counted first.
  const rows = $derived.by(() => {
    const found = data.rows.filter((row) => matches(row.name, repos.get(row.id)));
    return order === 'name' ? found.sort((a, b) => a.name.localeCompare(b.name)) : found;
  });
  const quiet = $derived(
    [...(projects.data ?? [])]
      .filter((p) => !data.rows.some((row) => row.id === p.id) && matches(p.name, p.repo_url))
      .sort((a, b) => a.name.localeCompare(b.name)),
  );
</script>

<svelte:head><title>Projects · Tandem</title></svelte:head>

{#snippet toSent()}<a class="pill" href="/send">Sent projects</a>{/snippet}

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Projects" dates={data.dates} actions={sending ? toSent : undefined} />
  <Problem error={overview.error ?? projects.error} retry={() => overview.error ? overview.refetch() : projects.refetch()} />

  <div class="finder">
    <label class="field">Find a project<input class="input" type="search" bind:value={find} placeholder="Name or repository" /></label>
    <div class="field"><span>Order</span><Select label="Order" bind:value={order} options={[{ value: 'time', label: 'Most time first' }, { value: 'name', label: 'By name' }]} /></div>
  </div>

  <section class="open projects" aria-labelledby="week-projects">
    <h2 id="week-projects">{data.period?.label ?? 'Day by day'}</h2>
    {#if !data.view && !projects.error}
      <div class="mt-3 grid gap-2">{#each [0, 1, 2] as i (i)}<Skeleton height="3.1rem" index={i} />{/each}</div>
    {:else if rows.length && data.period}
      <ul class="rows">
        {#each rows as row (row.id)}
          <li>
            <a href="/projects/{row.id}">{row.name}</a>
            <span>{duration(row.counted.reduce((a,b)=>a+b,0))} counted
              <small>{duration(row.alone.reduce((a,b)=>a+b,0))} agent outside project credit</small>
            </span>
          </li>
        {/each}
      </ul>
    {:else if rows.length}
      <ProjectGrid {rows} dates={data.dates} selected={chosen.day} />
    {:else}
      <p class="empty">{find ? 'No project with time in this range matches.' : 'No recorded time for this range.'}</p>
    {/if}
  </section>

  {#if quiet.length}
    <section class="card panel" aria-labelledby="quiet-projects">
      <h2 id="quiet-projects">No activity in this range</h2>
      <ul class="rows">
        {#each quiet as project (project.id)}
          <li>
            <span><b><a href="/projects/{project.id}">{project.name}</a></b><small>{project.repo_url.replace('https://', '') || 'No repository linked'}</small></span>
            <span class="actions">
              {#if project.public}<span class="badge is-quiet">On your profile</span>{/if}
              {#if project.archived}<span class="badge is-quiet">Archived</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    </section>
  {:else if projects.data && !projects.data.length}
    <section class="card panel">
      <p>No projects yet. One appears when a connected computer reports work in it.</p>
      <p><a href="/settings?section=devices">Check your computers and editors</a></p>
    </section>
  {/if}
</main>
