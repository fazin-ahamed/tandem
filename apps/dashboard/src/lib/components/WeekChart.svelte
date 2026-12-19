<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Time by day": the recorder dashboard's dot columns, each also a button that filters the page to that day. -->
<script lang="ts">
  import { DOTS, dotColumn, dotUnit, type DayTotals } from '#lib/dots.ts';
  import { dayLong, duration, shortDuration, spokenDuration } from '#lib/format.ts';

  let {
    days,
    dates,
    selected = $bindable(-1),
    loading = false,
    agentOnly = false,
  }: { days: DayTotals[]; dates: Date[]; selected?: number; loading?: boolean; agentOnly?: boolean } = $props();
  const title = $derived(agentOnly ? 'Agent time by day' : 'Time by day');

  const names = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const unit = $derived(dotUnit(days));
  const longest = $derived(Math.max(0, ...days.map((d) => d.counted + d.alone)));
  const today = $derived(dates.slice(0, 7).findIndex((d) => d.toDateString() === new Date().toDateString()));

  function spoken(i: number) {
    const day = days[i];
    const parts = [dayLong.format(dates[i]), `${spokenDuration(day.counted)} counted`];
    if (day.withAgent) parts.push(`${spokenDuration(day.withAgent)} of it with your agent`);
    if (day.alone) parts.push(`${spokenDuration(day.alone)} agent without you, not counted`);
    return parts.join(', ');
  }
</script>

<figure class="card chart-card" aria-label={title}>
  <div class="card-head">
    <div>
      <h2>{title}</h2>
      <p class="rule">Solid counts. Hollow doesn’t.</p>
    </div>
    <div class="legend">
      {#if !agentOnly}<span class="key">Your time</span>{/if}
      <span class="key key--tandem">With your agent</span>
      <span class="key key--solo">Agent without you</span>
      {#if longest}<span>1 dot = {unit} min</span>{/if}
    </div>
  </div>
  <div class="chart" role="group" aria-label="Filter by day">
    {#each names as name, i (name)}
      <button
        type="button"
        class="day"
        class:is-today={i === today}
        disabled={loading}
        aria-pressed={selected === i}
        aria-label={loading ? name : spoken(i)}
        title={loading ? undefined : `${dayLong.format(dates[i])}: ${duration(days[i].counted)} counted${days[i].alone ? `, ${duration(days[i].alone)} agent without you` : ''}`}
        onclick={() => (selected = selected === i ? -1 : i)}
      >
        <span class="stack" aria-hidden="true">
          {#each loading ? Array<string>(DOTS).fill('') : dotColumn(days[i], unit) as kind, dot (dot)}
            <i class="dot {kind}"></i>
          {/each}
        </span>
        <span class="day-time" aria-hidden="true">{loading ? '–' : shortDuration(days[i].counted) || '0m'}</span>
        <span class="day-solo" aria-hidden="true">{loading ? '' : shortDuration(days[i].alone)}</span>
        <span class="day-label">{name}</span>
      </button>
    {/each}
  </div>
</figure>
