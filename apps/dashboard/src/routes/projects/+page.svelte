<!-- SPDX-License-Identifier: AGPL-3.0-only
     Projects: the week day by day, then every project by name. -->
<script lang="ts">
  import ProjectGrid from '#lib/components/ProjectGrid.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';

  const data = weekData();
  const { projects, overview } = data;
  const all = $derived([...(projects.data ?? [])].sort((a, b) => a.name.localeCompare(b.name)));
</script>

<svelte:head><title>Projects · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Projects" dates={data.dates} />
  <Problem error={overview.error ?? projects.error} retry={() => overview.refetch()} />

  <section class="card projects" aria-labelledby="week-projects">
    <h2 id="week-projects">Day by day</h2>
    {#if !data.view && !projects.error}
      <div class="mt-3 grid gap-2">{#each [0, 1, 2] as i (i)}<Skeleton height="3.1rem" index={i} />{/each}</div>
    {:else if data.rows.length}
      <ProjectGrid rows={data.rows} dates={data.dates} selected={chosen.day} />
    {:else}
      <p class="empty">No recorded time for this week.</p>
    {/if}
  </section>

  <section class="card panel" aria-labelledby="all-projects">
    <h2 id="all-projects">All projects</h2>
    {#if all.length}
      <ul class="rows">
        {#each all as project (project.id)}
          <li>
            <span><b><a href="/projects/{project.id}">{project.name}</a></b><small>{project.repo_url.replace('https://', '') || 'No repository linked'}</small></span>
            <span class="actions">
              {#if project.public}<span class="badge is-quiet">On your profile</span>{/if}
              {#if project.archived}<span class="badge is-quiet">Archived</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    {:else if projects.data}
      <p class="empty">No projects yet.</p>
    {/if}
  </section>
</main>
