<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Coding time": the last fourteen days as one stream. Each day is a button over it: the shown week's days
     filter the page. Earlier days open their own week. In furry mode the stream is smooth hills. -->
<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import Icon from './Icon.svelte';
  import Bands from './Bands.svelte';
  import Water from './Water.svelte';
  import { wake } from '#lib/dots.ts';
  import { furry } from '#lib/furry.svelte.ts';
  import type { DayTotals } from '#lib/overview.ts';
  import { dayLong, weekdayShort, duration, monthDay, spokenDuration } from '#lib/format.ts';

  let {
    title = 'Coding time',
    who = 'you',
    ranged = false,
    agentOnly = false,
    days,
    dates,
    selected = -1,
    loading = false,
    onpick,
  }: { title?: string; /** Whose time it is, in the line that reads a day out. */ who?: string; agentOnly?:boolean; ranged?:boolean; days: DayTotals[]; dates: Date[]; selected?: number; loading?: boolean; onpick: (i: number) => void } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  let back = $state(0);
  const size = $derived(phone.current ? 7 : 14);
  const end = $derived(ranged ? Math.max(1, days.length - back) : days.length);
  const start = $derived(ranged ? Math.max(0, end - size) : 0);
  const columns = $derived(days.slice(start, end));
  const visibleDays = $derived(phone.current && !ranged ? days.slice(7) : columns);
  $effect(() => { void dates[0]?.getTime(); void size; back = 0; });
  const stream = $derived(loading ? [] : visibleDays.map((d) => ({ you: agentOnly ? 0 : d.counted - d.withAgent, with: d.withAgent, alone: d.alone ?? 0 })));
  const cell = $derived(phone.current ? 6 : 8);
  let water = $state<Water>();
  const today = $derived(dates.findIndex((d) => d.toDateString() === new Date().toDateString()));
  let hover = $state(-1);
  // The line under the title reads out the hovered day, else the picked one, else today.
  const tip = $derived(hover >= 0 && hover < days.length ? hover : selected >= 0 ? selected : today);

  // The hills have a marker on the day being read out.
  const first = $derived(phone.current && !ranged ? 7 : start);
  const mark = $derived(!loading && tip >= first && tip < end ? (tip - first + 0.5) / visibleDays.length : null);

  const label = (i: number) => (i === today ? 'Today' : monthDay.format(dates[i]));
  // Under a column there is only room for the day, so the month shows on the first one and where it changes.
  const under = (i: number) => (i === today ? 'Today' : phone.current ? weekdayShort.format(dates[i]) : i === start || dates[i].getDate() === 1 ? monthDay.format(dates[i]) : String(dates[i].getDate()));
  function spoken(i: number) {
    const day = days[i];
    const parts = [dayLong.format(dates[i]), `${spokenDuration(day.counted)} counted`];
    if (day.withAgent) parts.push(`${spokenDuration(day.withAgent)} of it with ${who === 'you' ? 'your' : 'an'} agent`);
    if (day.alone === null) parts.push('agent time unavailable');
    if (day.alone) parts.push(`${spokenDuration(day.alone)} agent outside counted work`);
    return parts.join(', ');
  }
</script>

<figure class="open fortnight" aria-labelledby="fortnight-title">
  <div class="card-head">
    <h2 id="fortnight-title">{agentOnly ? 'Agent time by day' : title}<small class="rule">{ranged ? days.length === 1 ? '1 day' : days.length+' days' : phone.current ? '7 days' : 'Last 14 days'}</small></h2>
    <p class="fn-tip legend" aria-hidden="true">
      {#if !loading && tip >= start && tip < end}
        {@const day = days[tip]}
        <strong>{label(tip)}</strong>
        {#if !agentOnly}<span class="key">{duration(day.counted - day.withAgent)} {who}</span>{/if}
        <span class="key key--tandem">{duration(day.withAgent)} with agent</span>
        <span class="key key--solo">{day.alone === null ? 'Agent time unavailable' : duration(day.alone) + ' agent outside counted work'}</span>
      {/if}
    </p>
  </div>
  {#if ranged && days.length > size}
    <div class="chart-nav">
      <button class="week-step" disabled={!start} aria-label="Earlier days" onclick={() => back += size}><Icon name="back" /></button>
      <span>{monthDay.format(dates[start])} to {monthDay.format(dates[end-1])}</span>
      <button class="week-step" disabled={!back} aria-label="Newer days" onclick={() => back -= size}><Icon name="forward" /></button>
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="fn-plot" class:ranged onpointerdown={(event) => water?.touch(event)}>
    {#if furry.on}<Bands bands={() => stream} {mark} />
    {:else}<Water bind:this={water} {cell} dots={(width, height) => (stream.length ? wake(stream, width, height, cell) : [])} />{/if}
    <div class="fn-cols" style:grid-template-columns={ranged ? `repeat(${columns.length}, minmax(0,1fr))` : undefined} role="group" aria-label="Pick a day">
      {#each columns as _, index (index + start)}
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
          <span class="fn-label">{under(i)}</span>
        </button>
      {/each}
    </div>
  </div>
</figure>
