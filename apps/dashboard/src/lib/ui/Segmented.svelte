<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" generics="T extends string">
  import { RadioGroup } from 'bits-ui';

  let { value = $bindable(), options, label }: { value: T; options: { value: T; label: string }[]; label: string } =
    $props();
</script>

<RadioGroup.Root bind:value={() => value, (next) => (value = next as T)} class="range-tabs" aria-label={label} orientation="horizontal">
  {#each options as option (option.value)}
    <RadioGroup.Item value={option.value} class="range-tab">{option.label}</RadioGroup.Item>
  {/each}
</RadioGroup.Root>
