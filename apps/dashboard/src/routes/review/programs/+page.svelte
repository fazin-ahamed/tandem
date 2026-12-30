<!-- SPDX-License-Identifier: AGPL-3.0-only
     The programs you lead: whether they take projects, and who reviews. Whoever runs this Tandem also starts them. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import Icon from '#lib/components/Icon.svelte';
  import ProgramTeam from '#lib/components/ProgramTeam.svelte';
  import { keys, me as meQuery, programs as programsQuery } from '#lib/queries.ts';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const client = useQueryClient();
  const member = createQuery(meQuery);
  const programs = createQuery(programsQuery);
  const runs = $derived(!!member.data?.operator);
  const led = $derived((programs.data ?? []).filter((p) => runs || p.role === 'lead'));

  let starting = $state(false);
  let name = $state('');
  let day = $state('');
  let lead = $state('');
  // The short name follows the name until someone types their own.
  let own = $state<string>();
  const slug = $derived(own ?? name.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').slice(0, 40).replace(/^-|-$/g, ''));
  const start = createMutation(() => ({
    mutationFn: (body: Schemas['NewProgram']) => unwrap(api.POST('/api/v1/programs', { body })),
    onSuccess: (_, body) => {
      starting = false;
      client.invalidateQueries({ queryKey: keys.programs });
      client.invalidateQueries({ queryKey: keys.me });
      toast(`${body.name} is open`);
    },
  }));
  function open() {
    [name, day, lead, own] = ['', new Date().toISOString().slice(0, 10), member.data?.handle ?? '', undefined];
    start.reset();
    starting = true;
  }
</script>

<svelte:head><title>Programs · Tandem</title></svelte:head>

<main class="view narrow" id="main" tabindex="-1">
  <div><a class="back" href="/review"><Icon name="back" size={16} />Review</a></div>
  <header class="page-head">
    <h1>Programs</h1>
    {#if runs}<button type="button" class="pill pill--primary" onclick={open}>Start a program</button>{/if}
  </header>
  <Problem error={programs.error} retry={() => programs.refetch()} />
  {#if programs.data}
    {#each led as program (program.slug)}
      <ProgramTeam {program} />
    {:else}
      <section class="card panel"><p>{runs ? 'No programs yet.' : 'You don’t lead a program.'}</p></section>
    {/each}
  {:else if !programs.error}
    <Skeleton height="14rem" />
  {/if}
</main>

<Dialog bind:open={starting} title="Start a program">
  <form class="stack-form" onsubmit={(event) => { event.preventDefault(); start.mutate({ name: name.trim(), slug, starts_on: day, lead: lead.trim() }); }}>
    <label class="field">Name<input class="input" bind:value={name} required maxlength="80" /></label>
    <label class="field">Short name <small>For addresses. It can’t change later</small><input class="input" bind:value={() => slug, (next) => (own = next)} required minlength="2" maxlength="40" pattern="[a-z0-9][a-z0-9\-]*[a-z0-9]" autocapitalize="none" spellcheck="false" /></label>
    <label class="field">First day that counts <small>As year-month-day, in UTC. Time before it never counts</small><input class="input" bind:value={day} required pattern="\d\d\d\d-\d\d-\d\d" inputmode="numeric" placeholder="2026-12-01" /></label>
    <label class="field">Who leads it <small>Their Tandem handle</small><input class="input" bind:value={lead} required autocapitalize="none" spellcheck="false" /></label>
    <Problem error={start.error} />
    <div class="actions">
      <button type="button" class="pill" onclick={() => (starting = false)}>Cancel</button>
      <button type="submit" class="pill pill--primary" disabled={start.isPending}>Start it</button>
    </div>
  </form>
</Dialog>

<style>
  .back { display: inline-flex; align-items: center; gap: .3rem; min-height: 40px; color: var(--muted); font-weight: 600; text-decoration: none; }
</style>
