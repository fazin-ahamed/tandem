<!-- SPDX-License-Identifier: AGPL-3.0-only
     The shell every chart sits in: a named picture, the gist in words, and the same figures as a table a
     screen reader can read instead of a drawing. Ported from the owner's own UI library, without its tokens. -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    caption,
    summary,
    rows = [],
    height,
    empty = false,
    emptyText = 'Nothing recorded yet.',
    children,
  }: {
    /** What the chart shows, for the accessible name. */
    caption: string;
    /** The shape of the data in a sentence, so the picture is not the only way to read it. */
    summary: string;
    /** The figures behind the picture, as a hidden table. Charts whose marks each say their own value pass none. */
    rows?: { label: string; text: string }[];
    /** The picture's height in pixels. Without it the chart sets its own height. */
    height?: number;
    empty?: boolean;
    emptyText?: string;
    children: Snippet;
  } = $props();
</script>

<figure class="frame">
  <figcaption class="sr-only">{summary}</figcaption>
  <div
    class="picture"
    class:is-empty={empty}
    role="group"
    aria-label={caption}
    style:height="{height ? `${height}px` : 'auto'}"
  >
    {#if empty}
      <p class="nothing">{emptyText}</p>
    {:else}
      {@render children()}
    {/if}
  </div>
  {#if rows.length}
    <!-- A table ignores a 1px width, so its wrapper is what stays hidden. -->
    <div class="sr-only">
    <table>
      <caption>{caption}</caption>
      <tbody>
        {#each rows as row, i (i)}
          <tr>
            <th scope="row">{row.label}</th>
            <td>{row.text}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    </div>
  {/if}
</figure>

<style>
  .frame {
    margin: 0;
    min-width: 0;
  }
  .picture {
    position: relative;
    min-width: 0;
  }
  .picture.is-empty {
    display: grid;
  }
  .nothing {
    display: grid;
    place-content: center;
    min-block-size: 5.5rem;
    padding-inline: 1rem;
    border: 1px dashed var(--line-strong);
    border-radius: 0.85rem;
    background: repeating-linear-gradient(135deg, var(--line) 0 5px, var(--shell) 5px 10px);
    color: var(--muted);
    font-size: 0.86rem;
    text-align: center;
  }
</style>
