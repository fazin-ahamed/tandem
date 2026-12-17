<!-- SPDX-License-Identifier: AGPL-3.0-only
     Corrects which project a stretch of already counted time belongs to. The total never changes: the time moves,
     it is not added. Every correction is listed and can be undone. A figure a program has pinned cannot be moved. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { duration } from '#lib/format.ts';
  import { keys, projects as projectsQuery } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  let { project, name }: { project: string; name: string } = $props();

  const client = useQueryClient();
  const all = createQuery(projectsQuery);
  const history = createQuery(() => ({ queryKey: keys.moves, queryFn: () => unwrap(api.GET('/api/v1/attribution-moves')) }));
  const others = $derived((all.data ?? []).filter((p) => p.id !== project && !p.archived));
  const label = (id: string) => (all.data ?? []).find((p) => p.id === id)?.name ?? 'another project';
  const mine = $derived((history.data?.moves ?? []).filter((m) => m.from_project === project || m.to_project === project));

  let target = $state('');
  let start = $state('');
  let end = $state('');
  let reason = $state('');
  let preview = $state<Schemas['AttributionMove'] | null>(null);
  const ready = $derived(Boolean(target && start && end && new Date(end) > new Date(start)));
  const body = (dry_run: boolean) => ({
    from_project: project,
    to_project: target,
    from: new Date(start).toISOString(),
    to: new Date(end).toISOString(),
    reason: reason.trim(),
    dry_run,
  });

  const check = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/attribution-moves', { body: body(true) })),
    onSuccess: (result) => (preview = result),
  }));
  const refresh = () => {
    client.invalidateQueries({ queryKey: keys.moves });
    // Every figure that reads the ledger may have changed hands.
    client.invalidateQueries();
  };
  const move = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/attribution-moves', { body: body(false) })),
    onSuccess: (result) => {
      preview = null;
      toast(`Moved ${duration(result.moved_seconds)}`);
      refresh();
    },
  }));
  const undo = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.POST('/api/v1/attribution-moves/{id}/undo', { params: { path: { id } } })),
    onSuccess: () => {
      toast('Moved back');
      refresh();
    },
  }));
  const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  const changed = () => (preview = null);
</script>

<section class="card panel" aria-labelledby="move-time">
  <h2 id="move-time">Move time to another project</h2>
  <p>
    Counted something under the wrong project? Pick the stretch and where it belongs. The time moves, so your total stays the same and
    nothing is counted twice. Each correction is listed below and can be undone.
  </p>
  {#if others.length === 0}
    <p class="rule">You need a second project to move time to.</p>
  {:else}
    <form
      class="stack-form"
      onsubmit={(event) => {
        event.preventDefault();
        check.mutate();
      }}
    >
      <label class="field">
        Move it to
        <select class="input" bind:value={target} onchange={changed} required>
          <option value="" disabled>Choose a project</option>
          {#each others as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
        </select>
      </label>
      <label class="field">From<input class="input" type="datetime-local" bind:value={start} oninput={changed} required /></label>
      <label class="field">Until<input class="input" type="datetime-local" bind:value={end} oninput={changed} required /></label>
      <label class="field">Reason <small>Optional, kept in the history</small><input class="input" bind:value={reason} maxlength="200" oninput={changed} /></label>
      <Problem error={check.error ?? move.error} />
      {#if preview}
        <p role="status">
          {#if preview.moved_seconds > 0}
            {duration(preview.moved_seconds)} of counted time in {name} would move to {label(preview.to_project)}. Your total stays the same.
          {:else}
            Nothing is counted for {name} in that stretch, so nothing would move.
          {/if}
        </p>
      {/if}
      <div class="actions">
        <button type="submit" class="pill" disabled={!ready || check.isPending}>Check what moves</button>
        <button type="button" class="pill pill--primary" disabled={!preview || preview.moved_seconds === 0 || move.isPending} onclick={() => move.mutate()}>Move this time</button>
      </div>
    </form>
  {/if}

  {#if mine.length}
    <h3>Corrections</h3>
    <ul class="moves">
      {#each mine as m (m.id)}
        <li>
          <span>
            {duration(m.moved_seconds)} from {label(m.from_project)} to {label(m.to_project)}, {when.format(new Date(m.from))} to {when.format(new Date(m.to))}
            {#if m.reason}<small>: {m.reason}</small>{/if}
            {#if m.undone_at}<small> Moved back {when.format(new Date(m.undone_at))}.</small>{/if}
          </span>
          {#if !m.undone_at}
            <button type="button" class="pill" disabled={undo.isPending} onclick={() => undo.mutate(m.id!)}>Undo</button>
          {/if}
        </li>
      {/each}
    </ul>
    <Problem error={undo.error} />
  {/if}
</section>

<style>
  .moves { list-style: none; margin: 0; padding: 0; display: grid; gap: 0.5rem; }
  .moves li { display: flex; justify-content: space-between; align-items: center; gap: 1rem; flex-wrap: wrap; }
</style>
