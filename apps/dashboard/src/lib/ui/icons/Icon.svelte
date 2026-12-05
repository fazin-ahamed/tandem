<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { icons, type IconName } from './icons.ts';

  let {
    name,
    size = 24,
    label = '',
  }: {
    /** A name from the icon data module. */
    name: IconName;
    /** Rendered edge in pixels; the drawing itself stays on the 24 grid. */
    size?: number;
    /** Omit it for a decorative icon, which then stays out of the a11y tree. */
    label?: string;
  } = $props();

  const icon = $derived(icons[name]);
  const parts = $derived(icon.hover.motion === 'draw' ? (icon.hover.parts ?? []) : []);
  const drawn = $derived(new Set(parts));
</script>

<svg
  class="kubai"
  viewBox="0 0 24 24"
  width={size}
  height={size}
  role={label ? 'img' : undefined}
  aria-label={label || undefined}
  aria-hidden={label ? undefined : 'true'}
  focusable="false"
>
  <g class="body" data-motion={icon.hover.motion}>
    {#each icon.layers as layer (layer.key)}
      {@const isDrawn = drawn.has(layer.key)}
      <path
        class="part"
        class:solid={layer.solid}
        d={layer.d}
        pathLength={isDrawn ? 1 : undefined}
        data-draw={isDrawn ? '' : undefined}
        data-step={isDrawn ? parts.indexOf(layer.key) : undefined}
      />
    {/each}
  </g>
</svg>

<style>
  .kubai {
    display: block;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .solid {
    fill: currentColor;
    stroke: none;
  }
  .body,
  .part {
    animation-fill-mode: both;
  }
  .body[data-motion^='slide'] {
    animation-duration: 780ms;
    animation-timing-function: cubic-bezier(0.3, 1.1, 0.5, 1);
  }
  .part[data-draw] {
    animation-duration: 380ms;
    animation-timing-function: cubic-bezier(0.33, 1, 0.68, 1);
  }
  .part[data-step='1'] {
    animation-delay: 120ms;
  }
  .part[data-step='2'] {
    animation-delay: 240ms;
  }
  /* The Kubai set plays one effect per icon, drawn out and sprung home. The strokes of `code`
     are 120 ms apart, matching its stagger; every frame stays inside the 24 grid. */
  @keyframes kubai-slide-right {
    0%,
    100% {
      transform: translateX(0);
    }
    30% {
      transform: translateX(1.6px);
    }
    55% {
      transform: translateX(-0.3px);
    }
  }
  @keyframes kubai-slide-diagonal {
    0%,
    100% {
      transform: translate(0, 0);
    }
    40% {
      transform: translate(-0.8px, 0.8px);
    }
  }
  @keyframes kubai-draw {
    from {
      stroke-dasharray: 1;
      stroke-dashoffset: 1;
    }
    to {
      stroke-dasharray: 1;
      stroke-dashoffset: 0;
    }
  }
  /* A control that owns its icons' hover marks itself; hovering the icon alone also plays. */
  @media (prefers-reduced-motion: no-preference) {
    :global([data-icon-hover]:hover) .body[data-motion='slide-right'],
    .kubai:hover .body[data-motion='slide-right'] {
      animation-name: kubai-slide-right;
    }
    :global([data-icon-hover]:hover) .body[data-motion='slide-diagonal'],
    .kubai:hover .body[data-motion='slide-diagonal'] {
      animation-name: kubai-slide-diagonal;
    }
    :global([data-icon-hover]:hover) .part[data-draw],
    .kubai:hover .part[data-draw] {
      animation-name: kubai-draw;
    }
  }
</style>
