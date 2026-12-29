<!-- SPDX-License-Identifier: AGPL-3.0-only
     Which days a page shows: the week arrows, and one panel with the usual spans beside a calendar. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { CalendarDate, getLocalTimeZone, today } from '@internationalized/date';
  import { DateRangeField, Popover, RangeCalendar, type DateRange } from 'bits-ui';
  import { monthDay } from '#lib/format.ts';
  import { chosen, moveWeek } from '#lib/week-state.svelte.ts';
  import { presets, ymd } from '#lib/week.ts';
  import Icon from './Icon.svelte';

  let { dates }: { dates: Date[] } = $props();
  const locale = navigator.language;
  const current = $derived(page.url.searchParams.get('range'));
  const span = $derived(`${monthDay.format(dates[0])} to ${monthDay.format(dates[6] ?? dates[0])}`);
  const label = $derived.by(() => {
    if (current === 'custom') {
      const [from, to] = [page.url.searchParams.get('from'), page.url.searchParams.get('to')];
      const day = (value: string | null) => (value ? monthDay.format(new Date(value + 'T00:00:00')) : '');
      return from === to ? day(from) : `${day(from)} to ${day(to)}`;
    }
    if (current && Object.hasOwn(presets, current)) return presets[current as keyof typeof presets];
    if (chosen.week === 0) return 'This week';
    return chosen.week === 1 ? 'Last week' : span;
  });
  // The dates behind a week's name. A range already says its own.
  const detail = $derived(!current && chosen.week < 2 ? span : '');

  let open = $state(false);
  let value = $state<DateRange>({ start: undefined, end: undefined });
  const asDate = (d: Date) => new CalendarDate(d.getFullYear(), d.getMonth() + 1, d.getDate());
  const latest = $derived(open ? today(getLocalTimeZone()) : undefined);
  const earliest = new CalendarDate(1970, 1, 1);
  const usable = $derived(
    !!value.start && !!latest && value.start.compare(earliest) >= 0 && (value.end ?? value.start).compare(latest) <= 0 && value.start.compare(value.end ?? value.start) <= 0,
  );

  // Each opening starts from the days on screen.
  function opened(next: boolean) {
    if (!next) return;
    const from = page.url.searchParams.get('from'), to = page.url.searchParams.get('to');
    const now = today(getLocalTimeZone());
    const first = current === 'custom' && from ? asDate(new Date(from + 'T00:00:00')) : asDate(dates[0]);
    const last = current === 'custom' && to ? asDate(new Date(to + 'T00:00:00')) : asDate(dates[Math.max(0, dates.length - 2)]);
    value = { start: first, end: last.compare(now) > 0 ? now : last };
  }
  function preset(key: string) {
    open = false;
    void goto(page.url.pathname + '?range=' + key);
  }
  function week(back: number) {
    open = false;
    // From a range there is no week to count from, so name it outright.
    if (current) void goto(page.url.pathname + (back ? `?week=${ymd(new Date(Date.now() - 7 * 86_400_000 * back))}` : ''));
    else moveWeek(back - chosen.week);
  }
  function apply() {
    if (!usable) return;
    open = false;
    const from = value.start!.toString(), to = (value.end ?? value.start!).toString();
    void goto(`${page.url.pathname}?range=custom&from=${from}&to=${to}`);
  }
  const listed = $derived(Object.entries(presets).filter(([key]) => key !== 'custom'));
</script>

<div class="range" class:is-week={!current}>
  {#if !current}
    <button type="button" class="range-step" onclick={() => moveWeek(1)} aria-label="Previous week"><Icon name="back" /></button>
  {/if}
  <Popover.Root bind:open onOpenChange={opened}>
    <Popover.Trigger class="range-trigger" aria-label="Choose time range: {label}">
      <Icon name="calendar" size={16} />
      <span aria-live="polite"><b>{label}</b>{#if detail}<small>{detail}</small>{/if}</span>
      <Icon name="chevron" size={15} />
    </Popover.Trigger>
    <Popover.Portal>
      <Popover.Content class="pop range-pop" sideOffset={8} collisionPadding={12} aria-label="Choose time range">
        <div class="range-presets">
          <button type="button" class="option" aria-pressed={!current && chosen.week === 0} onclick={() => week(0)}>This week</button>
          <button type="button" class="option" aria-pressed={!current && chosen.week === 1} onclick={() => week(1)}>Last week</button>
          {#each listed as [key, name] (key)}
            <button type="button" class="option" aria-pressed={current === key} onclick={() => preset(key)}>{name}</button>
          {/each}
        </div>
        <form class="range-custom" onsubmit={(e) => (e.preventDefault(), apply())}>
          <RangeCalendar.Root bind:value weekStartsOn={1} weekdayFormat="short" fixedWeeks minValue={earliest} maxValue={latest} {locale} class="calendar">
            {#snippet children({ months, weekdays })}
              <RangeCalendar.Header class="calendar-head">
                <RangeCalendar.PrevButton class="calendar-step"><Icon name="back" size={16} /></RangeCalendar.PrevButton>
                <RangeCalendar.Heading class="calendar-month" />
                <RangeCalendar.NextButton class="calendar-step"><Icon name="forward" size={16} /></RangeCalendar.NextButton>
              </RangeCalendar.Header>
              {#each months as month (month.value.month)}
                <RangeCalendar.Grid class="calendar-grid">
                  <RangeCalendar.GridHead>
                    <RangeCalendar.GridRow>
                      {#each weekdays as day, i (i)}<RangeCalendar.HeadCell>{day.slice(0, 2)}</RangeCalendar.HeadCell>{/each}
                    </RangeCalendar.GridRow>
                  </RangeCalendar.GridHead>
                  <RangeCalendar.GridBody>
                    {#each month.weeks as weekDays, i (i)}
                      <RangeCalendar.GridRow>
                        {#each weekDays as date (date.toString())}
                          <RangeCalendar.Cell {date} month={month.value}><RangeCalendar.Day class="calendar-day" /></RangeCalendar.Cell>
                        {/each}
                      </RangeCalendar.GridRow>
                    {/each}
                  </RangeCalendar.GridBody>
                </RangeCalendar.Grid>
              {/each}
            {/snippet}
          </RangeCalendar.Root>
          <div class="range-typed">
            <DateRangeField.Root bind:value={() => value, (next) => (value = next ?? { start: undefined, end: undefined })} {locale} class="date-field">
              {#each ['start', 'end'] as const as type (type)}
                <!-- The input sets its own role, so the name the screen reader says sits outside it. -->
                <span role="group" aria-label={type === 'start' ? 'From' : 'Through'}>
                  <DateRangeField.Input {type} class="date-input">
                    {#snippet children({ segments })}
                      {#each segments as { part, value: text }, i (part + i)}
                        <DateRangeField.Segment {part} class="date-segment">{text}</DateRangeField.Segment>
                      {/each}
                    {/snippet}
                  </DateRangeField.Input>
                </span>
                {#if type === 'start'}<span aria-hidden="true">to</span>{/if}
              {/each}
            </DateRangeField.Root>
            <button class="pill pill--primary pill--small" disabled={!usable}>Apply</button>
          </div>
        </form>
      </Popover.Content>
    </Popover.Portal>
  </Popover.Root>
  {#if !current}
    <button type="button" class="range-step" onclick={() => moveWeek(-1)} disabled={chosen.week === 0} aria-label="Next week"><Icon name="forward" /></button>
  {/if}
</div>
