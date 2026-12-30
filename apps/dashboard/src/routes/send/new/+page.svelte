<!-- SPDX-License-Identifier: AGPL-3.0-only
     Sending a project: which one, where to, the time that goes with it, and what to look at. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, ApiError, unwrap, type Schemas } from '#lib/api/client.ts';
  import SendForm from '#lib/components/SendForm.svelte';
  import TimeSent from '#lib/components/TimeSent.svelte';
  import { fullDay } from '#lib/format.ts';
  import { keys, programs as programsQuery, projects as projectsQuery } from '#lib/queries.ts';
  import { approvedBefore, localDate, time } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const client = useQueryClient();
  const programs = createQuery(programsQuery);
  const projects = createQuery(projectsQuery);
  const open = $derived((programs.data ?? []).filter((p) => p.open));
  let slug = $state(page.url.searchParams.get('program') ?? undefined);
  let project = $state(page.url.searchParams.get('project') ?? undefined);
  const program = $derived(open.find((p) => p.slug === slug) ?? (open.length === 1 ? open[0] : undefined));
  const chosen = $derived((projects.data ?? []).find((p) => p.id === project));
  const choices = $derived([...(projects.data ?? [])].sort((a, b) => a.name.localeCompare(b.name)).map((p) => ({ value: p.id, label: p.name })));
  // The repository can show that this was sent before from another project, so the time follows the link too.
  let typed = $state<string>();
  const code = $derived(typed ?? chosen?.repo_url ?? '');

  const preview = createQuery(() => ({
    queryKey: [...keys.programs, 'preview', program?.slug, project, code],
    enabled: !!program && !!chosen,
    retry: false,
    queryFn: () => unwrap(api.GET('/api/v1/programs/{slug}/preview', { params: { path: { slug: program!.slug }, query: { project_id: project!, code_url: code || undefined } } })),
  }));
  const why = $derived(preview.error instanceof ApiError ? preview.error.code : '');

  const send = createMutation(() => ({
    mutationFn: (details: Schemas['ProjectDetails']) => unwrap(api.POST('/api/v1/submissions', { body: { program: program!.slug, project_id: project!, details } })),
    onSuccess: ({ id }) => {
      client.invalidateQueries({ queryKey: keys.sent });
      toast(`Sent to ${program?.name}`);
      goto(`/send/${id}`);
    },
  }));
</script>

<svelte:head><title>Send a project · Tandem</title></svelte:head>

<main class="view narrow" id="main" tabindex="-1">
  <header class="page-head"><h1>{chosen && program ? `Send ${chosen.name} to ${program.name}` : 'Send a project'}</h1></header>
  <Problem error={programs.error ?? projects.error} retry={() => { programs.refetch(); projects.refetch(); }} />

  {#if programs.data && !open.length}
    <section class="card panel"><p>No program is taking projects here right now.</p></section>
  {:else if programs.data && projects.data}
    <div class="picks">
      <div class="field"><span>Project</span><Select label="Project" bind:value={project} options={choices} onchange={() => (typed = undefined)} /></div>
      {#if open.length > 1}<div class="field"><span>Program</span><Select label="Program" bind:value={() => program?.slug, (next) => (slug = next)} options={open.map((p) => ({ value: p.slug, label: p.name }))} /></div>{/if}
    </div>

    {#if program && chosen}
      {#if preview.data}
        <section class="card panel" aria-label="The time that goes with it">
          <p class="big">{time(preview.data.total_ms)}</p>
          {#if preview.data.earlier}
            <p>{approvedBefore(preview.data.earlier)}. It goes in as an update, with only the time since then.</p>
          {:else}
            <p>Counted since {program.name} began on {fullDay.format(localDate(program.starts_on))}.</p>
          {/if}
          <TimeSent days={preview.data.days} />
        </section>
      {:else if preview.error}
        <div class="notice" role="alert">
          <p>{preview.error.message}</p>
          {#if why === 'hackclub_needed'}<a class="pill" href="/settings">Open Settings</a>
          {:else if why === 'already_waiting'}<a class="pill" href="/send">See what you sent</a>
          {:else if !['nothing_new', 'declined', 'not_eligible', 'closed'].includes(why)}<button type="button" class="pill" onclick={() => preview.refetch()}>Try again</button>{/if}
        </div>
      {:else}
        <Skeleton height="19rem" />
      {/if}

      {#if preview.data || (preview.isFetching && typed !== undefined)}
        {#key project}
          <section class="card panel" aria-labelledby="about-it">
            <h2 id="about-it">About it</h2>
            <SendForm
              start={{ code_url: chosen.repo_url, demo_url: '', about: '', features: [''], whats_new: '' }}
              earlier={preview.data?.earlier}
              label={preview.data ? `Send ${time(preview.data.total_ms)}` : 'Send'}
              ready={!!preview.data}
              busy={send.isPending || send.isSuccess}
              error={send.error}
              oncode={(url) => (typed = url)}
              onsend={(details) => send.mutate(details)}
            />
          </section>
        {/key}
        <section class="open" aria-labelledby="they-see">
          <h2 id="they-see">What reviewers see</h2>
          <dl class="figures sees">
            <div><dt>This time by day, and how much was with an agent</dt><dd>Yes</dd></div>
            <div><dt>Updated count for this same period and shared repositories in this program</dt><dd>Yes</dd></div>
            <div><dt>What we notice in your activity times, your public repository and Hack Club’s list of approved projects</dt><dd>Yes</dd></div>
            <div><dt>Your handle and what you wrote here</dt><dd>Yes</dd></div>
            <div><dt>Your name, email, prompts, files and other projects</dt><dd>Never</dd></div>
          </dl>
          <p class="rule">You can see who opened it, and take it back.</p>
        </section>
      {/if}
    {/if}
  {:else if !programs.error && !projects.error}
    <Skeleton height="12rem" />
  {/if}
</main>

<style>
  .picks { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr)); gap: 1rem; }
  .sees { margin-block: 1rem .6rem; }
  .open { margin-block-start: 1.2rem; }
</style>
