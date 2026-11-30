<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Switch } from 'bits-ui';

  let {
    checked,
    label,
    hint = '',
    disabled = false,
    onchange,
  }: { checked: boolean; label: string; hint?: string; disabled?: boolean; onchange: (value: boolean) => void } =
    $props();
  const id = $props.id();
</script>

<div class="switch-row">
  <label for={id}>
    <strong>{label}</strong>
    {#if hint}<small class="block text-muted">{hint}</small>{/if}
  </label>
  <Switch.Root {id} {checked} {disabled} onCheckedChange={onchange} class="switch">
    <Switch.Thumb class="switch-thumb" />
  </Switch.Root>
</div>
