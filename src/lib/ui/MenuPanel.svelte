<script lang="ts" module>
  import type { Reason } from './unavailable'
  export interface MenuItem {
    label: string
    term?: string
    copy?: { value: string; label: string }
    title?: string
    searchText?: string
    context?: (event: MouseEvent) => void
    icon?: string
    tone?: 'add' | 'remove' | 'change'
    checked?: boolean
    /** Why the item cannot be chosen right now; shown when the grayed-out item is hovered. */
    disabled?: Reason
    divider?: boolean
    action: () => unknown
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import Icon from './Icon.svelte'
  import { copyShortcut } from '../clipboard'
  import { copyCommand } from './shortcuts'
  import { scaleOverlay } from './motion'
  import { textInputAttributes } from './textInputAttributes'
  import { unavailable } from './unavailable'
  let { items, title, close, point, anchor, anchorEdge = 'left', search }: {
    items: MenuItem[]; title?: string; close: (restore?: boolean) => void
    point?: { x: number; y: number }; anchor?: HTMLElement
    anchorEdge?: 'left' | 'right'
    search?: string
  } = $props()
  let panel: HTMLDivElement
  let left = $state(0)
  let top = $state(0)
  let origin = $state('0 0')
  let placed = $state(false)
  const listId = $props.id()
  const rowHeight = 40
  let input = $state<HTMLInputElement>()
  let list = $state<HTMLDivElement>()
  let query = $state('')
  let scroll = $state(0)
  let height = $state(0)
  let cursor = $state(-1)
  const matches = $derived.by(() => {
    const term = query.trim().toLowerCase()
    return term ? items.filter(item => `${item.label} ${item.searchText ?? item.term ?? ''}`.toLowerCase().includes(term)) : items
  })
  const first = $derived(Math.max(0, Math.min(matches.length - 1, Math.floor(scroll / rowHeight) - 3)))
  const end = $derived(Math.min(matches.length, first + Math.ceil(height / rowHeight) + 8))
  const activeOption = $derived(cursor >= first && cursor < end ? `${listId}-${cursor}` : undefined)
  const copyItem = $derived(items.find(item => item.copy && !item.disabled))
  function buttons() { return Array.from(panel.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')) }
  function place() {
    const rect = anchor?.getBoundingClientRect()
    const x = point?.x ?? rect?.[anchorEdge] ?? 0
    const y = point?.y ?? (rect?.bottom ?? 0) + 6
    const height = panel.offsetHeight
    const bottom = window.innerHeight - height - 8
    const opensAbove = rect && y > bottom
    left = Math.max(8, Math.min(x, window.innerWidth - panel.offsetWidth - 8))
    top = Math.max(8, Math.min(y, opensAbove ? rect.top - height - 6 : bottom))
    const originY = point?.y ?? (opensAbove ? rect.top : rect?.bottom) ?? top
    origin = `${x - left}px ${originY - top}px`
    placed = true
  }
  onMount(() => {
    place()
    const initial = input ?? buttons().find(button => button.getAttribute('aria-checked') === 'true') ?? buttons()[0] ?? panel
    initial.focus({ preventScroll: true })
    if (search) {
      const observer = new ResizeObserver(place)
      observer.observe(panel)
      return () => observer.disconnect()
    }
  })
  function outside(event: PointerEvent) {
    if (!panel.inert && event.target instanceof Node && !panel.contains(event.target) && !anchor?.contains(event.target)) close(false)
  }
  function pick(item: MenuItem) {
    if (item.disabled) return
    close(true)
    void item.action()
  }
  function filter(event: Event & { currentTarget: HTMLInputElement }) {
    query = event.currentTarget.value
    cursor = -1
    scroll = 0
    if (list) list.scrollTop = 0
  }
  function searchKeys(event: KeyboardEvent) {
    if (!list || !matches.length) return
    if (event.key === 'Enter') {
      const item = matches[cursor] ?? matches.find(item => !item.disabled)
      if (item) { event.preventDefault(); pick(item) }
      return
    }
    const down = event.key === 'ArrowDown'
    const up = event.key === 'ArrowUp'
    const home = event.key === 'Home' && cursor >= 0
    const end = event.key === 'End' && cursor >= 0
    if (!down && !up && !home && !end) return
    const step = down || home ? 1 : -1
    const last = matches.length - 1
    let next = home || (down && cursor < 0) ? 0 : end || (up && cursor < 0) ? last : cursor + step
    while (next >= 0 && next <= last && matches[next].disabled) next += step
    event.preventDefault()
    if (next < 0 || next > last) return
    cursor = next
    const row = next * rowHeight
    if (row < list.scrollTop) list.scrollTop = row
    else if (row + rowHeight > list.scrollTop + list.clientHeight) list.scrollTop = row + rowHeight - list.clientHeight
    scroll = list.scrollTop
  }
  function keys(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return
    if (copyItem && copyShortcut(event)) {
      event.preventDefault()
      void copyItem.action()
      return
    }
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); close(true); return }
    if (event.key === 'Tab') { close(false); return }
    if (search) { searchKeys(event); return }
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
<div class="menu-panel" class:search-panel={!!search} role={search ? 'group' : 'menu'} aria-label={title ?? '操作'} tabindex="-1" bind:this={panel} onkeydown={keys}
  data-copy-value={copyItem?.copy?.value} data-copy-label={copyItem?.copy?.label}
  transition:scaleOverlay|global
  onintrostart={() => { panel.inert = false }} onoutrostart={() => { panel.inert = true }}
  style:left={left + 'px'} style:top={top + 'px'} style:transform-origin={origin} style:opacity={placed ? 1 : 0}>
  {#snippet row(item: MenuItem, index?: number)}
    <button type="button" role={index !== undefined ? 'option' : item.checked === undefined ? 'menuitem' : 'menuitemradio'}
      aria-checked={index === undefined ? item.checked : undefined} aria-selected={index !== undefined ? !!item.checked : undefined}
      aria-setsize={index !== undefined ? matches.length : undefined} aria-posinset={index !== undefined ? index + 1 : undefined}
      id={index !== undefined ? `${listId}-${index}` : undefined} tabindex={index !== undefined ? -1 : undefined}
      class:cursor={index !== undefined && cursor === index}
      aria-keyshortcuts={item.copy ? copyCommand.aria : undefined}
      class={item.tone ? 'tone-' + item.tone : undefined} data-tooltip={item.title} {...unavailable(item.disabled)}
      oncontextmenu={event => { if (item.context) { event.preventDefault(); item.context(event) } }} onclick={() => pick(item)}>
      {#if item.icon}<Icon name={item.icon} />{/if}
      <span class="menu-label">
        <span>{item.label}</span>
        {#if item.term}<small>{item.term}</small>{/if}
      </span>
      {#if item.copy}<kbd class="shortcut" aria-hidden="true">{copyCommand.label}</kbd>{/if}
      {#if item.checked}<Icon name="check" size={14} />{/if}
    </button>
  {/snippet}
  {#if search}
    <input {...textInputAttributes} bind:this={input} value={query} oninput={filter} type="text" role="combobox" aria-autocomplete="list"
      aria-controls={listId} aria-expanded="true" aria-activedescendant={activeOption}
      aria-label={search} placeholder={search} />
    <div class="results" role="listbox" aria-label={title} id={listId} bind:this={list} bind:clientHeight={height}
      onscroll={event => scroll = event.currentTarget.scrollTop} style:--row-height={rowHeight + 'px'}>
      <div style:padding-top={first * rowHeight + 'px'} style:padding-bottom={(matches.length - end) * rowHeight + 'px'}>
        {#each matches.slice(first, end) as item, offset (item)}{@render row(item, first + offset)}{/each}
      </div>
    </div>
    {#if !matches.length}<p role="status">該当する項目がありません</p>{/if}
  {:else}
    {#if title}<div class="menu-title" data-tooltip={title}>{title}</div>{/if}
    {#each items as item}
      {#if item.divider}<div role="separator" class="menu-divider"></div>{/if}
      {@render row(item)}
    {/each}
  {/if}
</div>

<style>
  .menu-label { display: grid; gap: 2px; min-width: 0; }
  .menu-label small { color: var(--muted); font-size: 10px; font-weight: 400; line-height: 1.2;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .search-panel { width: min(340px, 85vw); display: grid; gap: 4px; overflow: hidden; }
  .results { max-height: min(48vh, 360px); overflow: auto; overscroll-behavior: contain; }
  .results :global(button) { height: var(--row-height); }
  .menu-panel button.cursor { color: var(--accent-hover); }
  .menu-panel button[aria-selected="true"] { font-weight: 750; }
  p { margin: 0; padding: 5px 8px; color: var(--muted); }
</style>
