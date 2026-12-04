<script lang="ts" generics="T extends string | number">
  import Dropdown from './Dropdown.svelte'
  import type { Reason } from './unavailable'
  let { value = $bindable(), options, label, icon, disabled, search }: {
    value: T; options: { value: T; label: string; disabled?: Reason; icon?: string }[]; label: string; icon?: string; disabled?: Reason; search?: string
  } = $props()
</script>

<Dropdown label={options.find(item => item.value === value)?.label ?? label} title={label} {icon} {disabled} {search}
  items={options.map(option => ({ label: option.label, icon: option.icon, disabled: option.disabled, checked: value === option.value, action: () => value = option.value }))} />
