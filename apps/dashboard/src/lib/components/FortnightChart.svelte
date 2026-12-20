<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Coding time": the last fourteen days as square columns, two squares wide. Each column is a button: the shown
     week's days filter the page, the week before's open that week. -->
<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import { dotColumn, dotUnit, type DayTotals } from '#lib/dots.ts';
  import { dayLong, weekdayShort, duration, monthDay, spokenDuration } from '#lib/format.ts';

  const SQUARES = 26;

  let {
    days,
    dates,
    selected = -1,
    loading = false,
    onpick,
  }: { days: DayTotals[]; dates: Date[]; selected?: number; loading?: boolean; onpick: (i: number) => void } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  const visibleDays = $derived(phone.current ? days.slice(7) : days);
  const unit = $derived(dotUnit(visibleDays, SQUARES));
  const today = $derived(dates.findIndex((d) => d.toDateString() === new Date().toDateString()));
  const anyAlone = $derived(visibleDays.some((d) => d.alone));
  let hover = $state(-1);
  // The tip shows the hovered day, else the picked one, else today.
  const tip = $derived(hover >= 0 ? hover : selected >= 0 ? selected : today);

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
      <h2 id="fortnight-title">Coding time</h2>
      <p class="rule">{phone.current ? '7 days' : 'Last 14 days, you and your agents'}{#if phone.current && !loading} · 1 square = {unit} min{/if}</p>
    </div>
    <div class="legend">
      <span class="key">You</span>
      <span class="key key--tandem">With your agent</span>
      {#if anyAlone}<span class="key key--solo">Agent alone</span>{/if}
      {#if !phone.current && !loading}<span>1 square = {unit} min</span>{/if}
    </div>
  </div>
  <div class="fn-plot">
    {#if !loading && tip >= 0}
      <p class="fn-tip" style:--at={(tip + 0.5) / days.length} style:--at7={(Math.max(0, tip - 7) + 0.5) / 7} aria-hidden="true">
        {label(tip)} <strong>{duration(days[tip].counted)}</strong>
        {#if days[tip].withAgent}<span>{duration(days[tip].withAgent)} with agent</span>{/if}
      </p>
    {/if}
    <div class="fn-cols" role="group" aria-label="Pick a day">
      {#each days as day, i (i)}
        <button
          type="button"
          class="fn-col"
          class:is-earlier={i < 7}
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
