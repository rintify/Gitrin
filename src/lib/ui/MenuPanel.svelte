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
    /** Items of a cascading menu that opens beside this item; `action` is not used. */
    children?: MenuItem[]
    action?: () => unknown
  }

  /** The search field label for a menu. Long lists always get one, so they render only the rows in view. */
  export function menuSearch(items: readonly MenuItem[], search?: string) {
    return search ?? (items.length > 30 ? '検索' : undefined)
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
  import VirtualList from './VirtualList.svelte'
  import MenuPanel from './MenuPanel.svelte'
  import { filterByText } from './textFilter'
  let { items, title, close, point, anchor, anchorEdge = 'left', search: requestedSearch, side = false, finish, autofocus = true, hover, leave }: {
    items: MenuItem[]; title?: string; close: (restore?: boolean) => void
    point?: { x: number; y: number }; anchor?: HTMLElement
    anchorEdge?: 'left' | 'right'
    search?: string
    /** Open beside the anchor as a cascading menu. */
    side?: boolean
    /** Closes every level after an item is chosen in a cascading menu. */
    finish?: () => void
    autofocus?: boolean
    hover?: () => void
    leave?: () => void
  } = $props()
  let panel: HTMLDivElement
  let left = $state(0)
  let top = $state(0)
  let origin = $state('0 0')
  let placed = $state(false)
  const listId = $props.id()
  const rowHeight = 40
  const search = $derived(menuSearch(items, requestedSearch))
  let input = $state<HTMLInputElement>()
  let list = $state<HTMLDivElement>()
  let results = $state<ReturnType<typeof VirtualList<MenuItem>>>()
  let query = $state('')
  let cursor = $state(-1)
  const matches = $derived(filterByText(items, query, item => `${item.label} ${item.searchText ?? item.term ?? ''}`))
  // Moving the cursor scrolls its row into view, so the active option is always rendered.
  const activeOption = $derived(cursor >= 0 ? `${listId}-${cursor}` : undefined)
  const copyItem = $derived(items.find(item => item.copy && !item.disabled))
  function buttons() { return Array.from(panel.querySelectorAll<HTMLButtonElement>(':scope > button:not(:disabled)')) }
  function placeSide(rect: DOMRect) {
    // Overlap the parent's padding so the pointer crosses no gap; flip left at the window edge.
    const width = panel.offsetWidth
    const height = panel.offsetHeight
    const gap = 3
    const opensLeft = rect.right + gap + width > window.innerWidth - 8 && rect.left - gap - width >= 8
    const x = opensLeft ? rect.left - gap : rect.right + gap
    left = opensLeft ? x - width : Math.max(8, Math.min(x, window.innerWidth - width - 8))
    top = Math.max(8, Math.min(rect.top - 5, window.innerHeight - height - 8))
    origin = `${x - left}px ${rect.top + rect.height / 2 - top}px`
    placed = true
  }
  function place() {
    const rect = anchor?.getBoundingClientRect()
    if (side && rect) { placeSide(rect); return }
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
    if (autofocus) initial.focus({ preventScroll: true })
    // Filtering, or items changing while open, can resize the panel; keep it placed in the window.
    const observer = new ResizeObserver(place)
    observer.observe(panel)
    return () => { observer.disconnect(); clearTimeout(hoverTimer) }
  })
  function outside(event: PointerEvent) {
    if (!panel.inert && event.target instanceof Node && !panel.contains(event.target) && !anchor?.contains(event.target)
      && !submenuHost?.contains(event.target)) close(false)
  }

  // Cascading menu: hovering a parent item opens its children beside it after
  // a short pause, so a pointer passing over the row does not flash a menu.
  let submenu = $state.raw<{ item: MenuItem; anchor: HTMLButtonElement; focus: boolean } | null>(null)
  let submenuHost = $state<HTMLDivElement>()
  let hoverTimer = 0
  const hoverDelay = 120
  function focusSubmenu() {
    submenuHost?.querySelector<HTMLButtonElement>('.menu-panel > button:not(:disabled)')?.focus({ preventScroll: true })
  }
  function openSubmenu(item: MenuItem, anchor: HTMLButtonElement, focus: boolean) {
    clearTimeout(hoverTimer)
    if (submenu?.item === item) { if (focus) focusSubmenu(); return }
    submenu = { item, anchor, focus }
  }
  function closeSubmenu(restore = false) {
    clearTimeout(hoverTimer)
    const anchor = submenu?.anchor
    submenu = null
    if (restore) anchor?.focus({ preventScroll: true })
  }
  function hoverRow(item: MenuItem, button: HTMLButtonElement) {
    clearTimeout(hoverTimer)
    if (submenu?.item === item) return
    if (!item.children && !submenu) return
    hoverTimer = window.setTimeout(() => {
      if (item.children && !item.disabled) openSubmenu(item, button, false)
      else closeSubmenu()
    }, hoverDelay)
  }
  function rowKeys(event: KeyboardEvent, item: MenuItem) {
    if (!item.children || item.disabled || event.key !== 'ArrowRight') return
    event.preventDefault()
    event.stopPropagation()
    openSubmenu(item, event.currentTarget as HTMLButtonElement, true)
  }

  function pick(item: MenuItem, button?: HTMLButtonElement) {
    if (item.disabled) return
    if (item.children) {
      if (button) openSubmenu(item, button, true)
      return
    }
    ;(finish ?? close)(true)
    void item.action?.()
  }
  function filter(event: Event & { currentTarget: HTMLInputElement }) {
    query = event.currentTarget.value
    cursor = -1
    results?.scrollToTop()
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
    results?.reveal(next)
  }
  function keys(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return
    if (copyItem && copyShortcut(event)) {
      event.preventDefault()
      void copyItem.action?.()
      return
    }
    if (event.key === 'Escape' || (side && event.key === 'ArrowLeft')) { event.preventDefault(); event.stopPropagation(); close(true); return }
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
<div class="menu-panel" class:search-panel={!!search} role={search ? 'group' : 'menu'} onpointerenter={hover} onpointerleave={leave} aria-label={title ?? '操作'} tabindex="-1" bind:this={panel} onkeydown={keys}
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
      aria-haspopup={item.children ? 'menu' : undefined} aria-expanded={item.children ? submenu?.item === item : undefined}
      class={item.tone ? 'tone-' + item.tone : undefined} class:open={!!item.children && submenu?.item === item}
      data-tooltip={item.title} {...unavailable(item.disabled)}
      onpointerenter={event => hoverRow(item, event.currentTarget)} onkeydown={event => rowKeys(event, item)}
      oncontextmenu={event => { if (item.context) { event.preventDefault(); item.context(event) } }} onclick={event => pick(item, event.currentTarget)}>
      {#if item.icon}<Icon name={item.icon} />{/if}
      <span class="menu-label">
        <span>{item.label}</span>
        {#if item.term}<small>{item.term}</small>{/if}
      </span>
      {#if item.copy}<kbd class="shortcut" aria-hidden="true">{copyCommand.label}</kbd>{/if}
      {#if item.checked}<Icon name="check" size={14} />{/if}
      {#if item.children}<span class="submenu-mark"><Icon name="right" size={14} /></span>{/if}
    </button>
  {/snippet}
  {#snippet result(item: MenuItem, index: number)}{@render row(item, index)}{/snippet}
  {#if search}
    <input {...textInputAttributes} bind:this={input} value={query} oninput={filter} type="text" role="combobox" aria-autocomplete="list"
      aria-controls={listId} aria-expanded="true" aria-activedescendant={activeOption}
      aria-label={search} placeholder={search} />
    <VirtualList bind:this={results} bind:element={list} class="results" role="listbox" aria-label={title} id={listId}
      items={matches} {rowHeight} key={item => item} row={result} overscan={3} />
    {#if !matches.length}<p role="status">該当する項目がありません</p>{/if}
  {:else}
    {#if title}<div class="menu-title" data-tooltip={title}>{title}</div>{/if}
    {#each items as item}
      {#if item.divider}<div role="separator" class="menu-divider"></div>{/if}
      {@render row(item)}
    {/each}
  {/if}
</div>
<!-- A sibling of the panel, so the parent's scroll and scale do not move the cascading menu. -->
<div class="submenu-host" bind:this={submenuHost}>
  {#if submenu?.item.children}
    {#key submenu.item}
      <MenuPanel items={submenu.item.children} anchor={submenu.anchor} side autofocus={submenu.focus}
        close={closeSubmenu} finish={() => (finish ?? close)(true)} hover={() => clearTimeout(hoverTimer)} />
    {/key}
  {/if}
</div>

<style>
  .submenu-host { display: contents; }
  .submenu-mark { flex: none !important; display: grid; place-items: center; margin-left: 8px; color: var(--muted); }
  .menu-panel button.open:not(:disabled) { background: #333; }
  .menu-label { display: grid; gap: 2px; min-width: 0; }
  .menu-label small { color: var(--muted); font-size: 10px; font-weight: 400; line-height: 1.2;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .search-panel { width: min(340px, 85vw); display: grid; gap: 4px; overflow: hidden; }
  .menu-panel :global(.results) { max-height: min(48vh, 360px); overflow: auto; overscroll-behavior: contain; }
  .menu-panel :global(.results button) { height: var(--row-height); }
  .menu-panel button.cursor { color: var(--accent-hover); }
  .menu-panel button[aria-selected="true"] { font-weight: 750; }
  p { margin: 0; padding: 5px 8px; color: var(--muted); }
</style>
