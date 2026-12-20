<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Coding time": the last fourteen days as square columns, two squares wide. Each column is a button: the shown
     week's days filter the page. Earlier days open their own week. -->
<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import { dotColumn, dotUnit, type DayTotals } from '#lib/dots.ts';
  import { dayLong, weekdayShort, duration, monthDay, spokenDuration } from '#lib/format.ts';

  const SQUARES = 26;

  let {
    ranged = false,
    agentOnly = false,
    days,
    dates,
    selected = -1,
    loading = false,
    onpick,
  }: { agentOnly?:boolean; ranged?:boolean; days: DayTotals[]; dates: Date[]; selected?: number; loading?: boolean; onpick: (i: number) => void } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  let back = $state(0);
  const size = $derived(phone.current ? 7 : 14);
  const end = $derived(ranged ? Math.max(1, days.length - back) : days.length);
  const start = $derived(ranged ? Math.max(0, end - size) : 0);
  const columns = $derived(days.slice(start, end));
  const visibleDays = $derived(phone.current && !ranged ? days.slice(7) : columns);
  $effect(() => { void dates[0]?.getTime(); void size; back = 0; });
  const unit = $derived(dotUnit(visibleDays, SQUARES));
  const today = $derived(dates.findIndex((d) => d.toDateString() === new Date().toDateString()));
  const anyAlone = $derived(visibleDays.some((d) => d.alone));
  let hover = $state(-1);
  // The tip shows the hovered day, else the picked one, else today.
  const tip = $derived(hover >= 0 && hover < days.length ? hover : selected >= 0 ? selected : today);

  const label = (i: number) => (i === today ? 'Today' : monthDay.format(dates[i]));
  function spoken(i: number) {
    const day = days[i];
    const parts = [dayLong.format(dates[i]), `${spokenDuration(day.counted)} counted`];
    if (day.withAgent) parts.push(`${spokenDuration(day.withAgent)} of it with your agent`);
    if (day.alone) parts.push(`${spokenDuration(day.alone)} agent without you, not counted`);
    return parts.join(', ');
  }
</script>

<figure class="card fortnight" aria-labelledby="fortnight-title">
  <div class="card-head">
    <div>
      <h2 id="fortnight-title">{agentOnly ? 'Agent time by day' : 'Coding time'}</h2>
      <p class="rule">{ranged ? days.length === 1 ? '1 day' : days.length+' days' : phone.current ? '7 days' : 'Last 14 days, you and your agents'}{#if phone.current && !loading} · 1 square = {unit} min{/if}</p>
    </div>
    <div class="legend">
      {#if !agentOnly}<span class="key">You</span>{/if}
      <span class="key key--tandem">With your agent</span>
      {#if anyAlone}<span class="key key--solo">Agent alone</span>{/if}
      {#if !phone.current && !loading}<span>1 square = {unit} min</span>{/if}
    </div>
  </div>
  {#if ranged && days.length > size}
    <div class="chart-nav">
      <button class="week-step" disabled={!start} aria-label="Earlier days" onclick={() => back += size}>‹</button>
      <span>{monthDay.format(dates[start])} – {monthDay.format(dates[end-1])}</span>
      <button class="week-step" disabled={!back} aria-label="Newer days" onclick={() => back -= size}>›</button>
    </div>
  {/if}
  <div class="fn-plot" class:ranged>
    {#if !loading && tip >= start && tip < end}
      <p class="fn-tip" style:--at={(tip + 0.5) / days.length} style:--at7={(Math.max(0, tip - 7) + 0.5) / 7} aria-hidden="true">
        {label(tip)} <strong>{duration(days[tip].counted)}</strong>
        {#if days[tip].withAgent && (!phone.current || !days[tip].alone)}<span>{duration(days[tip].withAgent)} with agent</span>{/if}
        {#if days[tip].alone}<span>{duration(days[tip].alone)} agent alone</span>{/if}
      </p>
    {/if}
    <div class="fn-cols" style:grid-template-columns={ranged ? `repeat(${columns.length}, minmax(0,1fr))` : undefined} role="group" aria-label="Pick a day">
      {#each columns as day, index (index + start)}
        {@const i = start + index}
        <button
          type="button"
          class="fn-col"
          class:is-earlier={!ranged && i < 7}
          class:is-lit={i === today || i === selected}
          disabled={loading}
          aria-pressed={i === selected}
          aria-label={loading ? monthDay.format(dates[i]) : spoken(i)}
          onclick={() => onpick(i)}
          onpointerenter={() => (hover = i)}
          onpointerleave={() => (hover = -1)}
          onfocus={() => (hover = i)}
          onblur={() => (hover = -1)}
        >
          <span class="fn-stack" aria-hidden="true">
            {#each loading ? Array<string>(SQUARES).fill('') : dotColumn(day, unit, SQUARES) as kind, s (s)}
              <i class="dot {kind}"></i>
            {/each}
          </span>
          <span class="fn-label">{i === today ? 'Today' : phone.current ? weekdayShort.format(dates[i]) : monthDay.format(dates[i])}</span>
        </button>
      {/each}
    </div>
  </div>
</figure>

<style>
.chart-nav {display:flex;align-items:center;justify-content:center;gap:.65rem;font-size:.8rem;color:var(--muted)}
.ranged .fn-tip { left:0; translate:none; }
.fn-col:is(:hover,:focus-visible) .fn-stack { filter:brightness(1.25); }
.fn-stack { transition:filter 160ms ease; }
@media(prefers-reduced-motion:reduce){ .fn-stack {transition:none} }
</style>
