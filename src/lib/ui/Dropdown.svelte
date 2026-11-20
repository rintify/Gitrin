<script lang="ts">
  import Icon from './Icon.svelte'
  import MenuPanel, { type MenuItem } from './MenuPanel.svelte'
  let { label, items, icon, compact = false, title, disabled = false }: {
    label: string; items: MenuItem[]; icon?: string; compact?: boolean; title?: string; disabled?: boolean
  } = $props()
  let open = $state(false)
  let anchor = $state<HTMLButtonElement>()
  function close(restore?: boolean) { open = false; if (restore) anchor?.focus({ preventScroll: true }) }
</script>
<button type="button" class="dropdown-trigger" class:compact class:more-trigger={icon === 'more'} bind:this={anchor} aria-label={title ?? label} title={title ?? label}
  aria-haspopup="menu" aria-expanded={open} {disabled} onclick={() => open = !open}
  onkeydown={event => { if (event.key === 'ArrowDown') { event.preventDefault(); open = true } }}>
  {#if icon}<Icon name={icon} />{/if}
  {#if !compact}<span class="truncate">{label}</span><Icon name="chevron" size={13} />{/if}
</button>
{#if open}<MenuPanel {items} {anchor} {close} title={compact ? title : undefined} />{/if}
