<!-- SPDX-License-Identifier: AGPL-3.0-only
     The projects you sent to programs, and how each one is doing. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { programs as programsQuery, sent as sentQuery } from '#lib/queries.ts';
  import { on, STATE, time } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const sent = createQuery(sentQuery);
  const programs = createQuery(programsQuery);
  const open = $derived((programs.data ?? []).filter((p) => p.open));
</script>

<svelte:head><title>Sent projects · Tandem</title></svelte:head>

<main class="view narrow" id="main" tabindex="-1">
  <header class="page-head">
    <h1>Sent projects</h1>
    {#if open.length}<a class="pill pill--primary" href="/send/new">Send a project</a>{/if}
  </header>
  <Problem error={sent.error} retry={() => sent.refetch()} />
  {#if sent.data?.length}
    <section class="card panel" aria-label="Sent projects">
      <ul class="rows">
        {#each sent.data as project (project.id)}
          <li>
            <span><b><a href="/send/{project.id}">{project.project_name}</a></b><small>{project.program}, sent {on(project.sent_at)} · {time(project.counted_ms ?? project.total_ms)}</small></span>
            <span class="badge {STATE[project.state]?.[1] ?? 'is-quiet'}">{project.unread ? 'New: ' : ''}{STATE[project.state]?.[0] ?? project.state}</span>
          </li>
        {/each}
      </ul>
    </section>
  {:else if sent.data}
    <section class="card panel"><p>{open.length ? `Nothing sent yet. ${open.map((p) => p.name).join(' and ')} ${open.length === 1 ? 'is' : 'are'} taking projects.` : 'Nothing sent yet, and no program is taking projects right now.'}</p></section>
  {:else if !sent.error}
    <Skeleton height="10rem" />
  {/if}
</main>
