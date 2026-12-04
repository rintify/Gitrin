<script lang="ts">
  import Icon from './Icon.svelte'
  import MenuPanel, { type MenuItem } from './MenuPanel.svelte'
  import { unavailable, type Reason } from './unavailable'
  let { label, items, icon, compact = false, title, disabled, search }: {
    label: string; items: MenuItem[]; icon?: string; compact?: boolean; title?: string; disabled?: Reason; search?: string
  } = $props()
  let open = $state(false)
  let anchor = $state<HTMLButtonElement>()
  function close(restore?: boolean) { open = false; if (restore) anchor?.focus({ preventScroll: true }) }
  $effect(() => { if (disabled) close() })
</script>
<button type="button" class="dropdown-trigger" class:compact class:more-trigger={icon === 'more'} bind:this={anchor} aria-label={title ?? label} data-tooltip={title ?? label}
  aria-haspopup={search ? 'listbox' : 'menu'} aria-expanded={open} {...unavailable(disabled)} onclick={() => open = !open}
  onkeydown={event => { if (event.key === 'ArrowDown') { event.preventDefault(); open = true } }}>
  {#if icon}<Icon name={icon} />{/if}
  {#if !compact}<span class="truncate">{label}</span><Icon name="chevron" size={13} />{/if}
</button>
{#if open && !disabled}<MenuPanel {items} {anchor} {close} {search} title={compact || search ? title ?? label : undefined} />{/if}
