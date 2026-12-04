<script lang="ts" generics="T">
  import type { Snippet } from 'svelte'
  import type { HTMLAttributes } from 'svelte/elements'

  /** A scrolling list that renders only the rows in view. Every row has the same height. */
  let { items, rowHeight, key, row, overscan = 4, element = $bindable(), onscroll, ...attributes }: {
    items: readonly T[]
    rowHeight: number
    key: (item: T, index: number) => unknown
    row: Snippet<[T, number]>
    overscan?: number
    element?: HTMLDivElement
  } & Omit<HTMLAttributes<HTMLDivElement>, 'children'> = $props()
  let scroll = $state(0)
  let height = $state(0)
  // Shrinking the items clamps scrollTop without always firing a scroll event, so clamp here too.
  const top = $derived(Math.max(0, Math.min(Math.floor(scroll / rowHeight), items.length - Math.ceil(height / rowHeight))))
  const first = $derived(Math.max(0, Math.min(items.length - 1, top - overscan)))
  const end = $derived(Math.min(items.length, top + Math.ceil(height / rowHeight) + overscan + 1))

  /** Scrolls the least distance that shows the row at `index`. */
  export function reveal(index: number) {
    if (!element) return
    const start = index * rowHeight
    if (start < element.scrollTop) element.scrollTop = start
    else if (start + rowHeight > element.scrollTop + element.clientHeight) element.scrollTop = start + rowHeight - element.clientHeight
    scroll = element.scrollTop
  }

  export function scrollToTop() {
    if (element) element.scrollTop = 0
    scroll = 0
  }
</script>

<div {...attributes} bind:this={element} bind:clientHeight={height} style:--row-height={rowHeight + 'px'}
  onscroll={event => { scroll = event.currentTarget.scrollTop; onscroll?.(event) }}>
  <div style:padding-top={first * rowHeight + 'px'} style:padding-bottom={Math.max(0, items.length - end) * rowHeight + 'px'}>
    {#each items.slice(first, end) as item, offset (key(item, first + offset))}{@render row(item, first + offset)}{/each}
  </div>
</div>
