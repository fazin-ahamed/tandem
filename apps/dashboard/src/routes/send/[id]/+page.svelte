<!-- SPDX-License-Identifier: AGPL-3.0-only
     One project you sent: where it stands, what they said, what to fix, and who looked at it. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import SendForm from '#lib/components/SendForm.svelte';
  import TimeSent from '#lib/components/TimeSent.svelte';
  import { when } from '#lib/format.ts';
  import { keys } from '#lib/queries.ts';
  import { bare, on, STATE, time } from '#lib/review.ts';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const id = $derived(page.params.id ?? '');
  const client = useQueryClient();
  const sent = createQuery(() => ({
    queryKey: [...keys.sent, id],
    queryFn: async () => {
      const found = await unwrap(api.GET('/api/v1/submissions/{id}', { params: { path: { id } } }));
      // Reading an answer is what makes it read, so the notice elsewhere can go.
      if (found.unread) client.invalidateQueries({ queryKey: keys.me });
      return found;
    },
  }));
  const it = $derived(sent.data);
  const answer = $derived(it && it.state !== 'waiting' ? it.answers.at(-1) : undefined);
  const older = $derived(it ? (answer ? it.answers.slice(0, -1) : it.answers) : []);
  const answered = $derived(!!it && ['approved', 'declined'].includes(it.state));

  const refresh = () => client.invalidateQueries({ queryKey: keys.sent });
  const again = createMutation(() => ({
    mutationFn: (body: Schemas['Resend']) => unwrap(api.POST('/api/v1/submissions/{id}/resend', { params: { path: { id } }, body })),
    onSuccess: () => { refresh(); toast('Sent back'); window.scrollTo(0, 0); },
  }));
  let response = $state('');
  const reply = createMutation(() => ({
    mutationFn: (body: Schemas['HoldReply']) => unwrap(api.POST('/api/v1/submissions/{id}/reply', { params: { path: { id } }, body })),
    onSuccess: () => { response = ''; refresh(); toast('Reply sent'); },
    onError: () => sent.refetch(),
  }));
  $effect(() => {
    if (id) { response = ''; reply.reset(); }
  });
  let taking = $state(false);
  const back = createMutation(() => ({
    mutationFn: () => unwrap(api.DELETE('/api/v1/submissions/{id}', { params: { path: { id } } })),
    onSuccess: async () => {
      taking = false;
      toast(answered ? 'The day by day detail is gone' : 'Taken back');
      if (!answered) await goto('/send');
      refresh();
    },
  }));
</script>

<svelte:head><title>{it?.project_name ?? 'Sent project'} · Tandem</title></svelte:head>

{#snippet said(told: Schemas['Told'])}
  {#if told.detail.fixes.length}<ul class="fixes">{#each told.detail.fixes as fix, i (i)}<li>{fix}</li>{/each}</ul>{/if}
  {#if told.action === 'hold'}<strong>Question from the reviewers</strong>{:else if told.action === 'release'}<strong>Review resumed</strong>{/if}
  {#if told.message}<p class="note">{told.message}</p>{/if}
  {#if told.detail.reply}<p class="note">Your reply · {told.detail.reply}</p>{/if}
{/snippet}

<main class="view narrow" id="main" tabindex="-1">
  <header class="page-head">
    <div>
      <h1>{it?.project_name ?? 'Sent project'}</h1>
      {#if it}<p class="page-context">Sent to {it.program} on {on(it.sent_at)}</p>{/if}
    </div>
    {#if it}<span class="badge {STATE[it.state]?.[1] ?? 'is-quiet'}">{STATE[it.state]?.[0] ?? it.state}</span>{/if}
  </header>
  <Problem error={sent.error} retry={() => sent.refetch()} />

  {#if it}
    <section class="card panel" aria-label="Answer">
      <p class="big">{time(it.counted_ms ?? it.total_ms)}</p>
      {#if it.state === 'waiting'}
        <p>{it.program} has it. You’ll see the answer here and on your Overview.</p>
      {:else if it.state === 'held'}
        <p>Review is paused while another reviewer checks your submission. Your hours haven’t changed.</p>
      {:else if it.state === 'approved'}
        <p>{it.counted_ms === it.total_ms ? `${it.program} approved all of it.` : `${it.program} approved this much of the ${time(it.total_ms)} you sent.`}</p>
        {#if answer?.detail.cuts.length}
          <dl class="figures">
            {#each answer.detail.cuts as cut, i (i)}<div><dt>{cut.why}</dt><dd>−{time(cut.minutes * 60_000)}</dd></div>{/each}
          </dl>
        {/if}
      {:else if it.state === 'fixes'}
        <p>{it.program} asked for {answer?.detail.fixes.length === 1 ? 'one fix' : `${answer?.detail.fixes.length ?? 'some'} fixes`}.</p>
      {:else}
        <p>{it.program} didn’t accept this one. Two people looked at it. If it looks wrong to you, ask their team.</p>
      {/if}
      {#if answer}{@render said(answer)}{/if}
      {#if it.state === 'held' && answer?.action === 'hold' && !answer.detail.reply}
        <form class="stack-form" onsubmit={(event) => { event.preventDefault(); reply.mutate({version: it.version, message: response}); }}>
          <label class="field">Your reply<textarea class="input" bind:value={response} required minlength="3" maxlength="2000"></textarea></label>
          <p class="rule">You can reply once. Share relevant context or a public commit link. Leave out private files, messages and personal details.</p>
          <Problem error={reply.error} />
          <button type="submit" class="pill pill--primary" disabled={reply.isPending || reply.isSuccess || response.trim().length < 3}>Send reply</button>
        </form>
      {/if}
    </section>

    {#if it.state === 'fixes'}
      <section class="card panel" aria-labelledby="again">
        <h2 id="again">Send it back</h2>
        <p>Your time is counted again, so the fixes are in it.</p>
        <SendForm fixing start={it} earlier={it.earlier} label="Send it back" busy={again.isPending || again.isSuccess} error={again.error} onsend={(details, note) => again.mutate({ note, details })} />
      </section>
    {/if}

    {#if it.days}<div class="open"><TimeSent days={it.days} /></div>{/if}

    <section class="open" aria-labelledby="sent-with">
      <h2 id="sent-with">What you sent</h2>
      <p>{it.about}</p>
      <dl class="figures">
        <div><dt>Code</dt><dd><a href={it.code_url} rel="noreferrer" target="_blank">{bare(it.code_url)}</a></dd></div>
        <div><dt>Demo</dt><dd><a href={it.demo_url} rel="noreferrer" target="_blank">{bare(it.demo_url)}</a></dd></div>
        <div><dt>To try</dt><dd>{#each it.features as feature, i (i)}<span class="line">{feature}</span>{/each}</dd></div>
        {#if it.earlier}<div><dt>New since {it.earlier.program}</dt><dd>{it.whats_new}</dd></div>{/if}
        <div><dt>Opened by</dt><dd>{#each it.opened as person (person.handle)}<span class="line">{person.handle}, {when(person.at)}</span>{:else}Nobody yet{/each}</dd></div>
      </dl>
    </section>

    {#if older.length}
      <section class="open" aria-labelledby="before">
        <h2 id="before">Before that</h2>
        {#each older as told, i (i)}<div class="told"><p class="rule">{on(told.at)}</p>{@render said(told)}</div>{/each}
      </section>
    {/if}

    {#if !answered || it.days}
      <div><button type="button" class="pill" onclick={() => { back.reset(); taking = true; }}>{answered ? 'Remove the day by day detail' : 'Take it back'}</button></div>
    {/if}
  {:else if !sent.error}
    <Skeleton height="12rem" /><Skeleton height="16rem" index={1} />
  {/if}
</main>

<Dialog
  bind:open={taking}
  title={answered ? 'Remove the day by day detail?' : 'Take it back?'}
  description={answered ? `${it?.program} keeps the total and the answer it gave.` : `${it?.program} can’t open it any more. You can send it again later.`}
>
  <Problem error={back.error} />
  <div class="actions">
    <button type="button" class="pill" onclick={() => (taking = false)}>Keep it</button>
    <button type="button" class="pill pill--primary" disabled={back.isPending} onclick={() => back.mutate()}>{answered ? 'Remove' : 'Take it back'}</button>
  </div>
</Dialog>

<style>
  .open { margin-block-start: 1.6rem; }
  .open > * + * { margin-block-start: .7rem; }
  .note { white-space: pre-line; overflow-wrap: anywhere; }
  .fixes { display: grid; gap: .3rem; padding-inline-start: 1.2rem; list-style: disc; }
  .line { display: block; }
  .figures dd { overflow-wrap: anywhere; }
  .told + .told { padding-block-start: .9rem; border-block-start: 1px solid var(--line); }
</style>
