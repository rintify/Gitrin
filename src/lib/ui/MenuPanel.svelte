<script lang="ts" module>
  export interface MenuItem {
    label: string
    term?: string
    copy?: { value: string; label: string }
    title?: string
    context?: (event: MouseEvent) => void
    icon?: string
    tone?: 'add' | 'remove' | 'change'
    checked?: boolean
    disabled?: boolean
    divider?: boolean
    action: () => unknown
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import Icon from './Icon.svelte'
  import { copyShortcut } from '../clipboard'
  import { copyCommand } from './shortcuts'
  import { flyView } from './motion'
  let { items, title, close, point, anchor, anchorEdge = 'left' }: {
    items: MenuItem[]; title?: string; close: (restore?: boolean) => void
    point?: { x: number; y: number }; anchor?: HTMLElement
    anchorEdge?: 'left' | 'right'
  } = $props()
  let panel: HTMLDivElement
  let left = $state(0)
  let top = $state(0)
  let placed = $state(false)
  const copyItem = $derived(items.find(item => item.copy && !item.disabled))
  function buttons() { return Array.from(panel.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')) }
  function place() {
    const rect = anchor?.getBoundingClientRect()
    const x = point?.x ?? rect?.[anchorEdge] ?? 0
    const y = point?.y ?? (rect?.bottom ?? 0) + 6
    left = Math.max(8, Math.min(x, window.innerWidth - panel.offsetWidth - 8))
    const bottom = window.innerHeight - panel.offsetHeight - 8
    top = Math.max(8, Math.min(y, y > bottom && rect ? rect.top - panel.offsetHeight - 6 : bottom))
    placed = true
  }
  onMount(() => {
    place()
    ;(buttons().find(button => button.getAttribute('aria-checked') === 'true') ?? buttons()[0] ?? panel).focus({ preventScroll: true })
  })
  function outside(event: PointerEvent) {
    if (!panel.inert && event.target instanceof Node && !panel.contains(event.target) && !anchor?.contains(event.target)) close(false)
  }
  function keys(event: KeyboardEvent) {
    if (copyItem && copyShortcut(event)) {
      event.preventDefault()
      void copyItem.action()
      return
    }
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); close(true); return }
    if (event.key === 'Tab') { close(false); return }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return
    const options = buttons()
    if (!options.length) return
    const current = options.indexOf(document.activeElement as HTMLButtonElement)
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? options.length - 1
      : (current + (event.key === 'ArrowDown' || current < 0 ? 1 : -1) + options.length) % options.length
    event.preventDefault()
    options[next].focus()
  }
</script>

<svelte:window onpointerdown={outside} onresize={place} />
<div class="menu-panel" role="menu" aria-label={title ?? '操作'} tabindex="-1" bind:this={panel} onkeydown={keys}
  data-copy-value={copyItem?.copy?.value} data-copy-label={copyItem?.copy?.label}
  transition:flyView|global={{ y: -4 }}
  onintrostart={() => { panel.inert = false }} onoutrostart={() => { panel.inert = true }}
  style:left={left + 'px'} style:top={top + 'px'} style:opacity={placed ? 1 : 0}>
  {#if title}<div class="menu-title" title={title}>{title}</div>{/if}
  {#each items as item}
    {#if item.divider}<div role="separator" class="menu-divider"></div>{/if}
    <button type="button" role={item.checked === undefined ? 'menuitem' : 'menuitemradio'} aria-checked={item.checked}
      aria-keyshortcuts={item.copy ? copyCommand.aria : undefined}
      class={item.tone ? 'tone-' + item.tone : undefined} title={item.title} disabled={item.disabled}
      oncontextmenu={event => { if (item.context) { event.preventDefault(); item.context(event) } }} onclick={() => {
        const action = item.action
        close(true)
        void action()
      }}>
      {#if item.icon}<Icon name={item.icon} />{/if}
      <span class="menu-label">
        <span>{item.label}</span>
        {#if item.term}<small>{item.term}</small>{/if}
      </span>
      {#if item.copy}<kbd class="shortcut" aria-hidden="true">{copyCommand.label}</kbd>{/if}
      {#if item.checked}<Icon name="check" size={14} />{/if}
    </button>
  {/each}
</div>

<style>
  .menu-label { display: grid; gap: 2px; min-width: 0; }
  .menu-label small { color: var(--muted); font-size: 10px; font-weight: 400; line-height: 1.2; }
</style>
