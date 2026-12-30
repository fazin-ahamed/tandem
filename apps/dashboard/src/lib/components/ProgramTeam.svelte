<!-- SPDX-License-Identifier: AGPL-3.0-only
     One program's people, and whether it takes projects. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { fullDay } from '#lib/format.ts';
  import { keys } from '#lib/queries.ts';
  import { localDate } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Switch from '#lib/ui/Switch.svelte';

  let { program }: { program: Schemas['Program'] } = $props();
  const client = useQueryClient();
  const params = $derived({ path: { slug: program.slug } });
  const team = createQuery(() => ({ queryKey: [...keys.programs, program.slug, 'team'], queryFn: () => unwrap(api.GET('/api/v1/programs/{slug}/team', { params })) }));
  const done = () => {
    client.invalidateQueries({ queryKey: keys.programs });
    client.invalidateQueries({ queryKey: keys.me });
  };
  let handle = $state('');
  const open = createMutation(() => ({ mutationFn: (value: boolean) => unwrap(api.PATCH('/api/v1/programs/{slug}', { params, body: { open: value } })), onSuccess: done }));
  const set = createMutation(() => ({
    mutationFn: (mate: Schemas['Teammate']) => unwrap(api.PUT('/api/v1/programs/{slug}/team', { params, body: mate })),
    onSuccess: () => { handle = ''; done(); },
    // A refused change goes back to what the server has.
    onError: () => client.invalidateQueries({ queryKey: [...keys.programs, program.slug, 'team'] }),
  }));
  const remove = createMutation(() => ({ mutationFn: (who: string) => unwrap(api.DELETE('/api/v1/programs/{slug}/team/{handle}', { params: { path: { slug: program.slug, handle: who } } })), onSuccess: done }));
  const busy = $derived(set.isPending || remove.isPending);
</script>

<section class="card panel" aria-labelledby="program-{program.slug}">
  <h2 id="program-{program.slug}">{program.name}</h2>
  <p class="rule">Counts time from {fullDay.format(localDate(program.starts_on))}, UTC</p>
  <Switch label="Taking projects" hint="Projects already sent still get an answer." checked={program.open} disabled={open.isPending} onchange={(value) => open.mutate(value)} />
  {#if team.data}
    <ul class="rows">
      {#each team.data as mate (mate.handle)}
        <li>
          <b>{mate.handle}</b>
          <span class="mate">
            <Select label="What {mate.handle} does" bind:value={() => mate.role, (role) => set.mutate({ handle: mate.handle, role: role! })} options={[{ value: 'lead', label: 'Lead' }, { value: 'reviewer', label: 'Reviewer' }]} disabled={busy} />
            <button type="button" class="pill" aria-label="Remove {mate.handle}" disabled={busy} onclick={() => remove.mutate(mate.handle)}>Remove</button>
          </span>
        </li>
      {/each}
    </ul>
    <form class="add" onsubmit={(event) => { event.preventDefault(); set.mutate({ handle: handle.trim(), role: 'reviewer' }); }}>
      <label class="field">Add a reviewer<input class="input" bind:value={handle} required placeholder="Their Tandem handle" autocapitalize="none" spellcheck="false" /></label>
      <button type="submit" class="pill" disabled={busy}>Add</button>
    </form>
  {:else if !team.error}
    <Skeleton height="6rem" />
  {/if}
  <Problem error={team.error ?? open.error ?? set.error ?? remove.error} />
</section>

<style>
  .mate { display: grid; grid-template-columns: 8.5rem auto; gap: .5rem; }
  .add { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: .5rem; align-items: end; }
</style>
