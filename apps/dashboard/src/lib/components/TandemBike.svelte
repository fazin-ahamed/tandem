<!-- SPDX-License-Identifier: AGPL-3.0-only
     Tandem's own picture: one bike, two riders. You steer in front, your agent pedals behind. An empty seat means
     that rider isn't there. -->
<script lang="ts">
  let { riders = 'both', moving = false }: { riders?: 'both' | 'you' | 'agent' | 'none'; moving?: boolean } = $props();
  const you = $derived(riders === 'both' || riders === 'you');
  const agent = $derived(riders === 'both' || riders === 'agent');
  const spokes = [0, 30, 60, 90, 120, 150];
</script>

<svg class="bike" class:is-moving={moving} viewBox="0 0 320 200" aria-hidden="true">
  <path class="road" d="M4 193H316" />
  {#each [62, 258] as x (x)}
    <g class="wheel">
      <circle class="tyre" cx={x} cy="150" r="39" />
      {#each spokes as angle (angle)}<path class="spoke" d="M{x - 33} 150H{x + 33}" transform="rotate({angle} {x} 150)" />{/each}
    </g>
  {/each}
  <path class="frame" d="M62 150H122L108 98L62 150M122 150H196L182 98H108M182 98L238 94M196 150L242 108M236 88L246 112L258 150" />
  <path class="bars" d="M236 88L233 76Q240 70 250 74M182 106L165 96L167 88" />
  <path class="saddle" d="M96 92H119M170 92H193" />
  <circle class="hub" cx="122" cy="150" r="9" />
  <circle class="hub" cx="196" cy="150" r="9" />

  {#if agent}
    <g class="rider rider--agent">
      <path class="limb" d="M110 86L137 112L124 139" />
      <path class="body" d="M108 83L122 62" />
      <path class="limb" d="M121 66L143 84L164 90" />
      <path class="antenna" d="M127 19V9" />
      <circle class="bulb" cx="127" cy="8" r="4.5" />
      <rect class="head" x="104" y="18" width="46" height="38" rx="13" />
      <circle class="eye" cx="127" cy="35" r="3.4" />
      <circle class="eye" cx="141" cy="35" r="3.4" />
      <path class="mouth" d="M128 45H140" />
    </g>
  {/if}
  {#if you}
    <g class="rider rider--you">
      <path class="limb" d="M184 86L214 112L197 163" />
      <path class="body" d="M182 83L199 60" />
      <path class="limb" d="M197 65L212 84L238 76" />
      <circle class="head" cx="207" cy="36" r="22" />
      <path class="hair" d="M187 28Q196 9 218 17Q210 24 187 28Z" />
      <circle class="eye" cx="209" cy="35" r="3.4" />
      <circle class="eye" cx="222" cy="35" r="3.4" />
      <path class="mouth" d="M209 45Q216 51 223 44" />
    </g>
  {/if}
  {#if !you}
    <g class="ghost">
      <rect x="177.5" y="44" width="26" height="55" rx="13" transform="rotate(36 190.5 71.5)" />
      <circle cx="207" cy="33" r="21" />
    </g>
  {/if}
</svg>

<style>
  .bike { display: block; width: 100%; max-width: 21rem; height: auto; overflow: visible; fill: none; stroke-linecap: round; stroke-linejoin: round; }
  .road { stroke: var(--line-strong); stroke-width: 3; stroke-dasharray: 16 12; }
  .tyre { stroke: var(--ink); stroke-width: 7; }
  .spoke { stroke: var(--line-strong); stroke-width: 2; }
  .wheel { transform-box: fill-box; transform-origin: center; }
  .frame { stroke: var(--brand); stroke-width: 7; }
  .bars, .saddle { stroke: var(--ink); stroke-width: 7; }
  .hub { fill: var(--card); stroke: var(--ink); stroke-width: 5; }
  .limb { stroke: var(--ink); stroke-width: 9; }
  .body { stroke-width: 26; }
  .rider--you .body { stroke: var(--brand); }
  .rider--you .head { fill: var(--card); stroke: var(--ink); stroke-width: 4.5; }
  .hair { fill: var(--ink); stroke: var(--ink); stroke-width: 3; }
  .rider--agent .body { stroke: var(--agent); }
  .rider--agent .head { fill: var(--agent); stroke: var(--ink); stroke-width: 4.5; }
  .antenna { stroke: var(--ink); stroke-width: 4; }
  .bulb { fill: var(--agent); stroke: var(--ink); stroke-width: 3; }
  .eye { fill: var(--ink); }
  .mouth { stroke: var(--ink); stroke-width: 3.5; }
  .ghost { fill: var(--card); stroke: var(--brand); stroke-width: 3; stroke-dasharray: 6 8; }
  @media (prefers-reduced-motion: no-preference) {
    .is-moving .wheel { animation: roll 1.6s linear infinite; }
    .is-moving .road { animation: road 700ms linear infinite; }
    .is-moving .rider { animation: bob 800ms ease-in-out infinite alternate; }
    .is-moving .rider--agent { animation-delay: -400ms; }
    @keyframes roll { to { transform: rotate(1turn); } }
    @keyframes road { to { stroke-dashoffset: 28; } }
    @keyframes bob { to { transform: translateY(2.5px); } }
  }
</style>
