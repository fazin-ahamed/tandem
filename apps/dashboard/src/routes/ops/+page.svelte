<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { monthDay, when } from '#lib/format.ts';
  import {
    availabilityBadge,
    barTone,
    candidateBadge,
    candidateLine,
    caseLine,
    counterexampleBadge,
    cpuLine,
    dayLine,
    freshness,
    gateBadge,
    holdLine,
    laneLine,
    percent,
    pointerLine,
  } from '#lib/ops.ts';
  import { keys, me } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Switch from '#lib/ui/Switch.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const client = useQueryClient();
  const signedIn = createQuery(() => me());
  const operator = $derived(signedIn.data?.operator === true);

  // An operator leaves this open on a screen, so it reads again by itself and stops when the tab is hidden.
  // A function, so each read sees the current answer rather than the one from the first render.
  const live = () => ({ refetchInterval: 30_000, refetchIntervalInBackground: false, enabled: operator });
  const health = createQuery(() => ({
    queryKey: keys.opsHealth,
    ...live(),
    queryFn: () => unwrap(api.GET('/api/v1/ops/health')),
  }));
  const coverage = createQuery(() => ({
    queryKey: keys.opsCoverage,
    ...live(),
    queryFn: () => unwrap(api.GET('/api/v1/ops/coverage')),
  }));
  const research = createQuery(() => ({
    queryKey: keys.opsResearch,
    ...live(),
    queryFn: () => unwrap(api.GET('/api/v1/ops/research')),
  }));
  const hold = createMutation(() => ({
    mutationFn: (paused: boolean) =>
      unwrap(api.POST('/api/v1/ops/research/hold', { body: { hold: paused } })),
    onSuccess: (_answer, paused) => {
      toast(paused ? 'Research is paused. Everything else keeps running.' : 'Research is running again.');
      client.invalidateQueries({ queryKey: ['ops'] });
    },
  }));

  const errors = $derived(health.error ?? coverage.error ?? research.error);
  const busy = $derived(health.isPending || coverage.isPending || research.isPending);
  const refetch = () => {
    void health.refetch();
    void coverage.refetch();
    void research.refetch();
  };
  const paused = $derived(research.data?.switch.operator_hold === true);
</script>

<svelte:head><title>Operations · Tandem</title></svelte:head>

<main class="page" id="main" tabindex="-1">
  <div class="title-row">
    <h1>Operations</h1>
    {#if health.data}
      <span class="rule">Read {when(health.data.at)} · again in 30s</span>
    {/if}
    {#if operator}
      <button type="button" class="pill pill--small" onclick={refetch} disabled={busy}>Read again</button>
    {/if}
  </div>

  {#if signedIn.data && !operator}
    <section class="card panel" aria-labelledby="nope">
      <h2 id="nope">Not for members</h2>
      <p>This page is for the people who run this Tandem, and only for the ones the server names at start-up.
        Your own hours, projects and devices are on the other pages.</p>
    </section>
  {:else}
    <Problem error={errors} retry={refetch} />

    {#if research.data}
      <section class="card panel" aria-labelledby="research-switch">
        <h2 id="research-switch">Research pause</h2>
        <p>One switch, for the research program only. Nothing here publishes, promotes or rolls back a release,
          and no answer on this page is anyone's figure: it is counts, versions and digests.</p>
        <Switch
          label="Pause research"
          hint={holdLine(research.data.switch)}
          checked={paused}
          disabled={hold.isPending || !!hold.error}
          onchange={(value) => hold.mutate(value)}
        />
        {#if hold.data?.paused}
          <p class="notice">Research is held. The scheduler reads this row at every start, so a restart keeps it.</p>
        {/if}
        <Problem error={hold.error} />
      </section>
    {/if}

    {#if busy && !health.data}
      <Skeleton height="9rem" />
      <Skeleton height="12rem" index={1} />
    {:else if health.data}
      {@const ingest = health.data.ingest}
      {@const reconcile = health.data.reconcile}
      {@const queue = health.data.research}
      {@const arrival = freshness(ingest.last_received_at)}
      {@const pass = freshness(reconcile.last_pass_at)}
      <section class="card panel" aria-labelledby="ingest-title">
        <h2 id="ingest-title">Ingestion</h2>
        <ul class="rows">
          <li>
            <span><b>Events received</b><small>The last day, and the last hour inside it</small></span>
            <strong>{ingest.events_last_day} · {ingest.events_last_hour} in an hour</strong>
          </li>
          <li>
            <span><b>Latest arrival</b><small>Any account, any device</small></span>
            <span class="badge {arrival.tone}">{arrival.label}</span>
          </li>
          <li>
            <span><b>Accounts sending</b><small>Distinct accounts with an event in the last day. A count, never a list.</small></span>
            <strong>{ingest.accounts_last_day}</strong>
          </li>
          <li>
            <span><b>Devices</b><small>{ingest.devices_seen_last_day} of {ingest.devices_total} sent something in the last day</small></span>
            <strong>{ingest.devices_total}</strong>
          </li>
          <li>
            <span><b>Sign-ins</b><small>Sessions created in the last day</small></span>
            <strong>{ingest.sign_ins_last_day}</strong>
          </li>
        </ul>
      </section>

      <section class="card panel" aria-labelledby="reconcile-title">
        <h2 id="reconcile-title">Reconciliation</h2>
        <ul class="rows">
          <li>
            <span><b>Members waiting</b><small>{reconcile.queue_overdue} overdue{reconcile.oldest_due_at ? `, oldest due ${when(reconcile.oldest_due_at)}` : ''}</small></span>
            <span class="badge {reconcile.queue_overdue ? 'is-warn' : 'is-good'}">{reconcile.queue_depth} queued</span>
          </li>
          <li>
            <span><b>Last pass</b><small>When a ledger was last recomputed</small></span>
            <span class="badge {pass.tone}">{pass.label}</span>
          </li>
          <li>
            <span><b>Ledgers kept</b><small>One per member with any time at all</small></span>
            <strong>{reconcile.ledgers}</strong>
          </li>
          <li>
            <span><b>Open credit chunks</b><small>Arrived, not yet tied to a ledger revision</small></span>
            <strong>{reconcile.open_chunks}</strong>
          </li>
          <li>
            <span><b>Webhooks</b><small>{reconcile.webhook_failed_last_day} died in the last day</small></span>
            <span class="badge {reconcile.webhook_failed_last_day ? 'is-bad' : 'is-good'}">{reconcile.webhook_pending} waiting</span>
          </li>
        </ul>
      </section>

      <section class="card panel" aria-labelledby="queue-title">
        <h2 id="queue-title">Research queue</h2>
        <p>The scheduler's own counts. A held queue is not a broken one; ingestion and reads run either way.</p>
        <ul class="rows">
          <li>
            <span><b>Queued and running</b><small>{queue.running} running{queue.expired_leases ? `, ${queue.expired_leases} with a lease that ran out` : ', no lease ran out'}</small></span>
            <strong>{queue.queued} queued</strong>
          </li>
          <li>
            <span><b>Paused</b><small>Cycles the scheduler held rather than cancelled</small></span>
            <span class="badge {queue.paused ? 'is-warn' : 'is-quiet'}">{queue.paused}</span>
          </li>
          <li>
            <span><b>Completed in the last day</b><small>Their own evidence, not a pass rate</small></span>
            <strong>{queue.completed_last_day}</strong>
          </li>
          <li>
            <span><b>Refused in the last day</b><small>{queue.sandbox_refusals_last_day} of them for want of a sandbox</small></span>
            <span class="badge {queue.refused_last_day ? 'is-warn' : 'is-good'}">{queue.refused_last_day}</span>
          </li>
        </ul>
      </section>
    {/if}

    {#if coverage.data}
      <section class="card panel" aria-labelledby="coverage-title">
        <h2 id="coverage-title">Source coverage</h2>
        <p>What each source kind's contracts claim, and what they were last seen delivering.</p>
        {#if coverage.data.capabilities.length}
          <ul class="rows">
            {#each coverage.data.capabilities as capability (capability.source_kind)}
              {@const availability = availabilityBadge(capability.available ? 'available' : capability.degraded ? 'degraded' : capability.absent ? 'absent' : 'unknown')}
              <li>
                <span>
                  <b>{capability.source_kind}</b>
                  <small>{capability.contracts} contract{capability.contracts === 1 ? '' : 's'} · {capability.available} available, {capability.degraded} degraded, {capability.absent} absent, {capability.unknown} unknown · {capability.transport_verified} verified on the wire · last seen {when(capability.last_observed_at)}</small>
                </span>
                <span class="badge {availability.tone}">{availability.label}</span>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="empty">No source has filed a capability contract yet.</p>
        {/if}
        {#if coverage.data.channels.length}
          <h3>Arrivals by channel, last day</h3>
          <ul class="rows">
            {#each coverage.data.channels as channel (channel.channel)}
              <li>
                <span><b>{channel.channel}</b></span>
                <strong>{channel.events_last_day}</strong>
              </li>
            {/each}
          </ul>
        {/if}
        {#if coverage.data.fields.length}
          <h3>Fields the contracts claim</h3>
          <ul class="rows">
            {#each coverage.data.fields as field (field.field)}
              <li>
                <span><b>{field.field}</b><small>Claimed by {field.contracts_claiming_it} contract{field.contracts_claiming_it === 1 ? '' : 's'}</small></span>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}

    {#if research.data}
      {@const quota = research.data.quota}
      {@const cpu = percent(quota.cpu_ms_today, quota.cpu_ms_ceiling)}
      {@const cases = percent(quota.cases_today, quota.cases_ceiling)}
      <section class="card panel" aria-labelledby="estimators-title">
        <h2 id="estimators-title">Estimator versions</h2>
        {#if research.data.pointer}
          <ul class="rows">
            <li>
              <span><b>Published</b><small>{pointerLine(research.data.pointer)}</small><small>artifact {research.data.pointer.artifact_digest.slice(0, 18)}…</small></span>
              <span class="badge is-good">active</span>
            </li>
          </ul>
        {:else}
          <p class="empty">Nothing is published yet, so every figure comes from the built-in policy.</p>
        {/if}
        {#if research.data.lane}
          <ul class="rows">
            <li>
              <span><b>Shadow lane</b><small>{laneLine(research.data.lane)}</small><small>{research.data.lane.metric_definition}</small></span>
              <span class="badge is-quiet">shadow only</span>
            </li>
          </ul>
        {:else}
          <p class="empty">No shadow revisions exist yet, so the experimental estimator has nothing to show.</p>
        {/if}
        {#if research.data.estimators.length}
          <h3>Approved definition epochs</h3>
          <ul class="rows">
            {#each research.data.estimators as estimator (`${estimator.policy_id}-${estimator.valid_from}`)}
              <li>
                <span><b>{estimator.policy_id}</b><small>{estimator.metric_definition} · {estimator.valid_from.slice(0, 10)} to {estimator.valid_to ? estimator.valid_to.slice(0, 10) : 'open'} · digest {estimator.policy_digest.slice(0, 18)}…</small></span>
                <span class="badge {estimator.aggregable ? 'is-warn' : 'is-quiet'}">{estimator.aggregable ? 'sums across' : 'one unit'}</span>
              </li>
            {/each}
          </ul>
        {/if}
        {#if research.data.history.length}
          <h3>Pointer moves</h3>
          <ul class="rows">
            {#each research.data.history as event, i (`${i}-${event.at}`)}
              <li>
                <span><b>{event.action}</b><small>{event.estimator_version} · {event.reason} · {event.to_artifact_digest.slice(0, 18)}…</small></span>
                <span class="badge {event.action === 'rollback' ? 'is-bad' : 'is-good'}">{when(event.at)}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="card panel split" aria-labelledby="quota-title">
        <h2 id="quota-title">Cost against the day's ceiling</h2>
        <p>{holdLine(research.data.switch)} {dayLine(quota.cpu_ms_today, quota.cpu_ms_ceiling)}.</p>
        <h3>CPU</h3>
        <div class="split-bar" role="img" aria-label={`${cpu}% of the daily CPU ceiling used`}>
          <span class={barTone(cpu)} style="flex-grow: {cpu}"></span>
          <span style="flex-grow: {100 - cpu}"></span>
        </div>
        <p>{cpuLine(quota.cpu_ms_today, quota.cpu_ms_ceiling)} · {cpu}%</p>
        <h3>Cases</h3>
        <div class="split-bar" role="img" aria-label={`${cases}% of the daily case ceiling used`}>
          <span class={barTone(cases)} style="flex-grow: {cases}"></span>
          <span style="flex-grow: {100 - cases}"></span>
        </div>
        <p>{caseLine(quota.cases_today, quota.cases_ceiling)} · {cases}%</p>
        {#if Object.keys(quota.bands).length}
          <ul class="rows">
            {#each Object.entries(quota.bands) as [band, count] (band)}
              <li>
                <span><b>{band} band</b><small>Cycles with a recorded attempt today</small></span>
                <strong>{count}</strong>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="card panel" aria-labelledby="candidates-title">
        <h2 id="candidates-title">Candidates and their gates</h2>
        <p>A gate is what the frozen holdout said about one candidate. Nothing here promotes anything.</p>
        {#if research.data.candidates.length}
          <ul class="rows">
            {#each research.data.candidates as candidate (candidate.id)}
              {@const state = candidateBadge(candidate.state)}
              {@const gate = candidate.gate ? gateBadge(candidate.gate.state) : null}
              <li>
                <span>
                  <b>{candidate.artifact_digest.slice(0, 18)}…</b>
                  <small>{candidateLine(candidate)}</small>
                  {#if candidate.gate}<small>{candidate.gate.cases} cases{candidate.gate.ci_low !== null && candidate.gate.ci_high !== null ? ` · effect ${candidate.gate.ci_low} to ${candidate.gate.ci_high}` : ''} · {when(candidate.gate.finished_at)}</small>{/if}
                  <small>engine {candidate.engine_version} · updated {when(candidate.updated_at)}</small>
                </span>
                <span class="badge {gate ? gate.tone : state.tone}">{gate ? gate.label : state.label}</span>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="empty">No candidate has been registered yet.</p>
        {/if}
      </section>

      <section class="card panel" aria-labelledby="counter-title">
        <h2 id="counter-title">Latest counterexamples</h2>
        <p>The failures the program is working from, with their digest and their fixture name. The case itself
          stays in the fixture store: no prompts, no code and no paths appear here.</p>
        {#if research.data.counterexamples.length}
          <ul class="rows">
            {#each research.data.counterexamples as failure (failure.id)}
              {@const status = counterexampleBadge(failure.status)}
              <li>
                <span>
                  <b>{failure.signature}</b>
                  <small>{failure.split} split · {failure.minimized ? 'minimized' : 'not minimized'} · {failure.failure_digest.slice(0, 18)}…{failure.fixture_ref ? ` · fixture ${failure.fixture_ref}` : ''}</small>
                  <small>opened {when(failure.opened_at)} · expires {monthDay.format(new Date(failure.expires_at))}</small>
                </span>
                <span class="badge {status.tone}">{status.label}</span>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="empty">No counterexample has been filed. Nothing has contradicted the estimator.</p>
        {/if}
      </section>
    {/if}
  {/if}
</main>
