<!-- SPDX-License-Identifier: AGPL-3.0-only
     One of the two characters, pictured from the landing page's own 3D ones. Pink and round is you, yellow and square is
     your agent. -->
<script lang="ts">
  import agent from '#lib/pals/agent.webp';
  import asleepYou from '#lib/pals/you-asleep.webp';
  import you from '#lib/pals/you.webp';

  let { who, asleep = false }: { who: 'you' | 'agent'; asleep?: boolean } = $props();
</script>

<img class="pal pal--{who}" src={who === 'agent' ? agent : asleep ? asleepYou : you} alt="" width="320" height="320" draggable="false" />
