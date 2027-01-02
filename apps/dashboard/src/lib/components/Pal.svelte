<!-- SPDX-License-Identifier: AGPL-3.0-only
     One of the two characters, pictured from the landing page's own 3D ones. Pink and round is you, yellow and square is
     your agent. In furry mode you are a red panda and the square has arms and legs. -->
<script lang="ts">
  import agent from '#lib/pals/agent.webp';
  import asleepYou from '#lib/pals/you-asleep.webp';
  import furryAgent from '#lib/pals/furry/agent.webp';
  import furryAsleepYou from '#lib/pals/furry/you-asleep.webp';
  import furryYou from '#lib/pals/furry/you.webp';
  import you from '#lib/pals/you.webp';
  import { furry } from '#lib/furry.svelte.ts';

  let { who, asleep = false }: { who: 'you' | 'agent'; asleep?: boolean } = $props();
  const [mine, sleeping, its] = $derived(furry.on ? [furryYou, furryAsleepYou, furryAgent] : [you, asleepYou, agent]);
</script>

<img class="pal pal--{who}" src={who === 'agent' ? its : asleep ? sleeping : mine} alt="" width="320" height="320" draggable="false" />
