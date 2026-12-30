<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A choice from a list, in the site's own shape. The system's list can't be styled and opens white. -->
<script lang="ts" generics="T extends string | number">
  import { Select } from 'bits-ui';
  import Icon from '#lib/components/Icon.svelte';

  let {
    value = $bindable(),
    options,
    label,
    placeholder = 'Choose',
    disabled = false,
    onchange,
  }: {
    value: T | undefined;
    options: { value: T; label: string }[];
    label: string;
    placeholder?: string;
    disabled?: boolean;
    onchange?: (value: T) => void;
  } = $props();

  // The list deals in strings, so a number goes and comes back by its spelling.
  const items = $derived(options.map((o) => ({ value: String(o.value), label: o.label })));
  const picked = $derived(options.find((o) => o.value === value));
  function pick(next: string) {
    const option = options.find((o) => String(o.value) === next);
    if (!option) return;
    value = option.value;
    onchange?.(option.value);
  }
</script>

<Select.Root type="single" value={picked ? String(picked.value) : ''} onValueChange={pick} {items} {disabled}>
  <Select.Trigger class="input select-trigger" aria-label={label}>
    <span class:is-empty={!picked}>{picked?.label ?? placeholder}</span>
    <Icon name="chevron" size={16} />
  </Select.Trigger>
  <Select.Portal>
    <Select.Content class="pop select-pop" align="end" sideOffset={6} collisionPadding={12}>
      <Select.Viewport>
        {#each items as item (item.value)}
          <Select.Item value={item.value} label={item.label} class="option">
            {#snippet children({ selected })}<span>{item.label}</span>{#if selected}<Icon name="check" size={16} />{/if}{/snippet}
          </Select.Item>
        {/each}
      </Select.Viewport>
    </Select.Content>
  </Select.Portal>
</Select.Root>
