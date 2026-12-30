<!-- SPDX-License-Identifier: AGPL-3.0-only
     What was checked about a sent project, the most serious first. None of it decides anything. -->
<script lang="ts">
  import type { CreateQueryResult } from '@tanstack/svelte-query';
  import type { Schemas } from '#lib/api/client.ts';
  import { bare, checkDays, count, dates, GROUPS, on, time, utc } from '#lib/review.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import CodeBeside from './CodeBeside.svelte';

  type Finding = Schemas['ReviewFinding'];
  let { it, check, refresh, ask, cut, cuttable }: {
    it: Schemas['Case'];
    check: CreateQueryResult<Schemas['ReviewEvidence']>;
    refresh: () => void;
    /** Missing when this project isn't waiting for an answer from this person. */
    ask?: (question: string) => void;
    cut?: (finding: Finding) => void;
    /** Whether its time can still come off: not taken off already, and something is left to approve. */
    cuttable: (finding: Finding) => 'yes' | 'done' | 'no';
  } = $props();

  const result = $derived(check.error ? undefined : check.data);
  const balance = $derived(checkDays(it));
  const KINDS: Record<string, string> = { activity: 'activity', code: 'repository' };
  const names = (state: string) => (result?.checks ?? []).filter((c) => c.state === state).map((c) => KINDS[c.kind] ?? c.kind).join(' and ');
  const running = $derived(names('waiting'));
  const failed = $derived(names('failed'));
  const quiet = $derived(!!result && !running && !failed && !!result.checks.length && !result.findings.some((f) => f.weight === 'conflict' || f.weight === 'ask'));
  const coverage: Record<string, string> = {
    supported: 'Records support the count. They cannot establish who did the work.',
    limited: 'Some time has limited supporting records. Offline work can leave gaps.',
    inconsistent: 'Some records conflict. Tandem already excluded those parts. Avoid deducting them twice.',
    unavailable: 'No supporting records available. This alone tells us nothing about the maker.',
  };
  const relation = (s: Schemas['Ship']) => [s.same_code ? 'same code' : s.same_demo ? 'same demo' : 'same maker', s.whose === 'other' ? 'another person' : '', s.shared ? 'shared by many' : ''].filter(Boolean).join(', ');
</script>

<div class="checks">
  <div class="card-head">
    <h2>Investigation</h2>
    {#if it.days}<button class="pill pill--small" type="button" disabled={check.isFetching} onclick={() => check.refetch()}>Recheck</button>{/if}
  </div>
  {#if !it.days}
    <p>The maker removed the daily detail. A new comparison is unavailable.</p>
  {:else}
    <Problem error={check.error} retry={() => check.refetch()} />
    {#if check.isPending}<Skeleton height="7rem" />
    {:else if result && result.version !== it.version}
      <p role="alert">This submission changed. Reload before deciding.</p>
      <button type="button" class="pill" onclick={refresh}>Reload submission</button>
    {:else if result}
      {#if running}<p role="status">Still checking the {running}. This page updates by itself.</p>{/if}
      {#if failed}<p>The {failed} couldn’t be checked. Have a look yourself.</p>{/if}
      {#if !result.checks.length}<p>Sent before these checks existed, so its activity and repository weren’t checked.</p>{/if}
      {#if quiet}<p>Nothing stands out.</p>{/if}
      {#if result.overlaps_approval}
        <p role="alert">An earlier Tandem approval overlaps this window for the same maker and project or repository. Approval is blocked.</p>
      {/if}

      {#each GROUPS as [weight, name, look] (weight)}
        {@const found = result.findings.filter((f) => f.weight === weight)}
        {#if found.length}
          <section aria-label={name}>
            <h3><span class="badge {look}">{name}</span></h3>
            <ul>
              {#each found as f, i (f.id + i)}
                <li class="finding">
                  <h4>{f.title}</h4>
                  <p>{f.seen}</p>
                  {#if f.days && f.days.length > 1}<p class="rule">{dates(f.days)}</p>{/if}
                  {#if f.usual}<p class="usual"><b>Keep in mind:</b> {f.usual}</p>{/if}
                  {#if (ask && f.ask) || (cut && f.affected_ms)}
                    <div class="actions">
                      {#if ask && f.ask}<button type="button" class="pill pill--small" onclick={() => ask(f.ask!)}>Ask {it.maker}</button>{/if}
                      {#if cut && f.affected_ms}
                        {@const can = cuttable(f)}
                        {#if can === 'done'}<span class="rule">Taken off</span>
                        {:else if can === 'yes'}<button type="button" class="pill pill--small" onclick={() => cut(f)}>Take {time(f.affected_ms)} off</button>{/if}
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
          </section>
        {/if}
      {/each}

      <section>
        <h3>Repository</h3>
        <p><a href={it.code_url} target="_blank" rel="noreferrer">{bare(it.code_url)}</a></p>
        {#if result.code}
          {@const code = result.code}
          <p>{code.more ? 'At least ' : ''}{count(code.commits, 'commit')} in the sent time, {code.before} before it.{code.lines == null ? '' : ` About ${code.lines.toLocaleString('en-US')} lines of code added.`}</p>
          {#if it.days.length || code.days.length}<CodeBeside days={it.days} code={code.days} />{/if}
        {/if}
        <p>{result.other_makers ? count(result.other_makers, 'other maker') + ' in this program submitted the same repository.' : 'No other maker in this program submitted this repository.'}</p>
      </section>

      {#if result.ships}
        <section>
          <h3>Approved across Hack Club</h3>
          {#if result.ships.length}
            <ul class="ships">
              {#each result.ships as s, i (i)}
                <li>
                  <span><b>{s.program}</b><small>{on(s.approved_at)}, {new Date(s.approved_at).getUTCFullYear()}{s.hours != null ? `, ${s.hours}h` : ''}, {relation(s)}</small></span>
                  {#if s.code}<a href="https://{s.code}" target="_blank" rel="noreferrer">{s.code.replace(/^github\.com\//, '')}</a>{/if}
                </li>
              {/each}
            </ul>
          {:else}<p>No approved project by this maker, or with this code or demo.</p>{/if}
          {#if result.ships_checked_at}<p class="rule">List read {utc(Date.parse(result.ships_checked_at))}</p>{/if}
        </section>
      {/if}

      {@const now = result.recount}
      <section>
        <h3>Official count</h3>
        {#if now}
          {@const delta = now.total_ms - it.total_ms}
          <dl class="figures">
            <div><dt>When sent</dt><dd>{time(it.total_ms)}</dd></div>
            <div><dt>Latest count</dt><dd>{time(now.total_ms)}</dd></div>
            <div><dt>Difference</dt><dd>{delta ? (delta > 0 ? '+' : '−') + time(Math.abs(delta)) : 'No change'}</dd></div>
          </dl>
          {#if now.changed_days.length}<p>Changed days: {dates(now.changed_days)}</p>{/if}
          {#if delta || now.changed_days.length}
            <p class="rule">Late uploads or corrections can change the count. Ask what changed before adjusting hours. The submitted figure stays fixed.</p>
          {/if}
          <p class="rule">Count as of {utc(Date.parse(now.as_of))}</p>
        {:else}
          <p>Comparison unavailable. The count may be pending or the counting policy may have changed.</p>
        {/if}
      </section>
    {/if}
    <details>
      <summary>Submitted record</summary>
      <p>{balance === 'balanced' ? 'The daily totals add up and fit inside the submitted window.' : 'Daily totals could not be reconciled. Check for a counting error before acting.'}</p>
      <p class="rule">{coverage[it.coverage] ?? coverage.unavailable}</p>
      <dl class="figures">
        <div><dt>From</dt><dd>{utc(it.from_ms)}</dd></div>
        <div><dt>Until</dt><dd>{utc(it.to_ms)}</dd></div>
        <div><dt>Policy · revision</dt><dd>{it.policy_id} · {it.revision}</dd></div>
      </dl>
    </details>
  {/if}
  <section>
    <h3>Maker’s declaration</h3>
    <p>{it.maker} confirmed this is their work and wasn’t for school, pay or another hackathon.</p>
    {#if it.verified != null}<p class="rule">Hack Club account · {it.verified ? 'Verified' : 'Not verified yet'}</p>{/if}
  </section>
</div>

<style>
  .checks, section, details[open] { display: grid; grid-template-columns: minmax(0, 1fr); gap: .65rem; }
  section, details { border-top: 1px solid var(--line); padding-top: 1rem; margin-top: .4rem; }
  summary { cursor: pointer; font-weight: 600; font-size: 1.05rem; }
  details :is(p, dl) { margin-block-start: .5rem; }
  h3 { font-weight: 600; font-size: 1.05rem; }
  h4 { margin: 0; font-weight: 600; font-size: 1.05rem; }
  dd { font-variant-numeric: tabular-nums; }
  .checks p, a { overflow-wrap: anywhere; }
  .finding { display: grid; gap: .4rem; padding-block: .85rem; }
  .finding + .finding { border-block-start: 1px solid var(--line); }
  .finding:first-child { padding-block-start: .2rem; }
  .finding:last-child { padding-block-end: .2rem; }
  .usual { color: var(--muted); }
  .usual b { font-weight: 600; }
  .finding .actions { display: flex; flex-wrap: wrap; align-items: center; justify-content: start; gap: .5rem; margin-block-start: .3rem; }
  .ships li { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: .2rem 1rem; padding-block: .6rem; border-block-end: 1px solid var(--line); }
  .ships small { display: block; color: var(--muted); font-size: .9rem; }
  .ships a { min-width: 0; }
</style>
