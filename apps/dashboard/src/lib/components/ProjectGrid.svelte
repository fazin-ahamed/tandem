<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { dayLong, duration, shortDuration, spokenDuration } from '#lib/format.ts';
  import type { ProjectWeek } from '#lib/overview.ts';

  let { rows, dates, selected }: { rows: ProjectWeek[]; dates: Date[]; selected: number } = $props();
  const names = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const pick = (values: number[]) => (selected < 0 ? values.reduce((a, b) => a + b, 0) : values[selected]);
</script>

<div class="grid-head" aria-hidden="true">
  <span>Project</span>
  {#each names as name, i (name)}<span class:is-marked={i === selected}>{name}</span>{/each}
  <span>Total</span>
</div>
<ul>
  {#each rows as row (row.id)}
    <li class="project tone-{row.tone}">
      <span class="project-who">
        <span class="project-marker" aria-hidden="true">{row.name.slice(0, 1).toUpperCase()}</span>
        <span class="project-name"><a href="/projects/{row.id}" data-tip={row.name.length > 18 ? row.name : undefined}>{row.name}</a></span>
      </span>
      <span class="cells" aria-hidden="true">
        {#each row.counted as counted, i (i)}
          {@const alone = row.alone[i]}
          <span
            class="cell"
            class:is-on={counted > 0}
            class:has-solo={counted > 0 && alone > 0}
            class:is-solo={!counted && alone > 0}
            class:is-rest={!counted && !alone && i > 4}
            class:is-marked={i === selected}
            data-tip="{dayLong.format(dates[i])}: {duration(counted)} counted{alone ? `, ${duration(alone)} agent outside project credit` : ''}"
          >{shortDuration(counted || alone)}</span>
        {/each}
      </span>
      <span class="sr-only">
        {#if selected < 0}
          {row.counted.map((c, i) => [c ? `${names[i]} ${spokenDuration(c)}` : '', row.alone[i] ? `${names[i]} ${spokenDuration(row.alone[i])} agent outside project credit` : ''].filter(Boolean).join(', ')).filter(Boolean).join(', ')}
        {:else if row.counted[selected] || row.alone[selected]}
          {row.counted[selected] ? `${names[selected]} ${spokenDuration(row.counted[selected])} counted` : ''}{row.counted[selected] && row.alone[selected] ? ', ' : ''}{row.alone[selected] ? `${names[selected]} ${spokenDuration(row.alone[selected])} agent outside project credit` : ''}
        {:else}
          {names[selected]} no counted time
        {/if}
      </span>
      <span class="duration">
        {pick(row.counted) ? duration(pick(row.counted)) : pick(row.alone) ? '0m' : 'No time yet'}
        {#if pick(row.alone)}<small>{duration(pick(row.alone))} alone</small>{/if}
      </span>
    </li>
  {/each}
</ul>
