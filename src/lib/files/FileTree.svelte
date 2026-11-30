<script lang="ts" generics="T">
  import { tick, untrack, type Snippet } from 'svelte'
  import { buildFileTree, fileTreeIndent, fileTreeRows, fileTreeLayout, visibleFileTreeRows } from './fileTree'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'
  import { createViewCrossfade, reducedMotion } from '../ui/motion'
  import type { CopyText } from '../clipboard'
  import { isContextMenuKey } from '../ui/contextMenu.svelte'

  let { files, pathFor, keyFor = pathFor, row, scroller, ondirectorymenu, copyText }: {
    files: readonly T[]
    scroller?: HTMLElement
    copyText?: CopyText
    pathFor: (file: T) => string
    keyFor?: (file: T) => string
    row: Snippet<[T, string]>
    ondirectorymenu?: (event: MouseEvent | KeyboardEvent, path: string) => void
  } = $props()
  let width = $state(0)
  let top = $state(0)
  let height = $state(0)
  let region = $state<HTMLDivElement>()
  let content = $state<HTMLDivElement>()
  const tree = $derived(buildFileTree(files, pathFor))
  const rows = $derived(fileTreeRows(tree, width))
  const layout = $derived(fileTreeLayout(rows, keyFor))
  const visible = $derived(visibleFileTreeRows(layout, top, height))
  const windowTop = $derived(visible[0]?.top ?? 0)
  const windowHeight = $derived((visible.at(-1)?.bottom ?? 0) - windowTop)
  const crossfade = createViewCrossfade()
  let swipedLayout: typeof layout | undefined
  let previous: typeof layout | undefined
  let activeGuide = $state.raw<{ path: string; depth: number }>()
  let pendingFocus: { top: number; focus: () => void } | undefined
  let focusRequest = 0

  function cancelPendingFocus() {
    pendingFocus = undefined
    focusRequest++
  }

  $effect(() => {
    const target = scroller
    if (!target) return
    function measure() {
      if (!target) return
      top = target.scrollTop
      height = target.clientHeight
      if (pendingFocus && Math.abs(pendingFocus.top - top) < 1) {
        const { focus } = pendingFocus
        pendingFocus = undefined
        void tick().then(focus)
      }
    }
    const observer = new ResizeObserver(measure)
    observer.observe(target)
    target.addEventListener('scroll', measure, { passive: true })
    target.addEventListener('wheel', cancelPendingFocus, { passive: true })
    target.addEventListener('pointerdown', cancelPendingFocus)
    measure()
    return () => {
      observer.disconnect()
      target.removeEventListener('scroll', measure)
      target.removeEventListener('wheel', cancelPendingFocus)
      target.removeEventListener('pointerdown', cancelPendingFocus)
      cancelPendingFocus()
    }
  })

  $effect.pre(() => {
    const next = layout
    if (previous && previous !== swipedLayout) {
      const before = previous
      untrack(() => {
        const a = visibleFileTreeRows(before, top, height)
        const b = visible
        if (a.length !== b.length || a.some((entry, i) =>
          entry.key !== b[i].key || entry.top !== b[i].top || entry.row.depth !== b[i].row.depth)) {
          crossfade(region, content)
        }
      })
    }
    swipedLayout = undefined
    previous = next
  })

  export async function swipeRemovedFiles(remaining: ReadonlySet<string>) {
    if (!scroller || !content || reducedMotion()) return
    const viewport = scroller.getBoundingClientRect()
    const removed = Array.from(content.querySelectorAll<HTMLElement>('[data-file-path]')).filter(node => {
      if (remaining.has(node.dataset.filePath!)) return false
      const bounds = node.getBoundingClientRect()
      return bounds.bottom > viewport.top && bounds.top < viewport.bottom
    }).reverse()
    if (!removed.length) return

    swipedLayout = layout
    const stagger = Math.min(35, 120 / Math.max(1, removed.length - 1))
    const duration = 300 - stagger * (removed.length - 1)
    const animations = removed.map((node, index) => node.animate([
      { transform: 'translateX(0)', opacity: 1 },
      { transform: 'translateX(100%)', opacity: 0 },
    ], { duration, delay: index * stagger, easing: 'ease-in', fill: 'forwards' }))
    await Promise.allSettled(animations.map(animation => animation.finished))
    for (const animation of animations) animation.cancel()
  }

  export async function focusFile(key: string, selector: string, smooth = false) {
    const position = layout.files.get('file:' + key)
    if (!scroller || !region || !position) return
    const scrollTop = scroller.scrollTop
    const viewportTop = scroller.getBoundingClientRect().top + scroller.clientTop
    const treeOffset = region.getBoundingClientRect().top - viewportTop + scrollTop
    const rowTop = treeOffset + position.top
    const rowBottom = treeOffset + position.bottom
    const viewportHeight = scroller.clientHeight
    const nearest = rowTop < scrollTop ? rowTop : rowBottom > scrollTop + viewportHeight ? rowBottom - viewportHeight : scrollTop
    const destination = Math.max(0, Math.min(nearest, scroller.scrollHeight - viewportHeight))
    const request = ++focusRequest
    pendingFocus = undefined
    const origin = document.activeElement
    function focus() {
      if (request === focusRequest && document.activeElement === origin) {
        region?.querySelector<HTMLButtonElement>(selector)?.focus({ preventScroll: true })
      }
    }
    if (smooth && !reducedMotion() && Math.abs(destination - scrollTop) >= 1) {
      pendingFocus = { top: destination, focus }
      scroller.scrollTo({ top: destination, behavior: 'smooth' })
      return
    }
    scroller.scrollTop = destination
    top = scroller.scrollTop
    await tick()
    focus()
  }
</script>

<div class="tree motion-region" role="list" bind:this={region} bind:clientWidth={width}
  style:height={layout.height + 'px'} style:--indent={fileTreeIndent + 'px'} onpointerleave={() => activeGuide = undefined}>
  <div class="tree-window" bind:this={content} style:top={windowTop + 'px'} style:height={windowHeight + 'px'}>
    {#each visible as { row: entry, top: offset, key } (key)}
      {@const guideDepth = activeGuide && entry.path.startsWith(activeGuide.path) ? activeGuide.depth : entry.depth}
      <div role="listitem" class="tree-row" data-file-path={entry.kind === 'file' ? entry.path : undefined} style:top={offset - windowTop + 'px'} style:--gutter={entry.depth * fileTreeIndent + 'px'}
        style:--highlight={guideDepth < entry.depth ? guideDepth * fileTreeIndent + 'px' : undefined}
        onpointerenter={() => activeGuide = entry.kind === 'directory' ? { path: entry.path, depth: entry.depth }
          : entry.parentPath ? { path: entry.parentPath, depth: entry.depth - 1 } : undefined}>
        <div class="tree-entry copy-value">
          {#if entry.kind === 'directory'}
            {#snippet directoryContents()}
              <Icon name="folder" size={12} />
              <span class="truncate">{entry.label}</span>
            {/snippet}
            {#if ondirectorymenu}
              <button class="directory quiet" type="button" title={entry.path} aria-haspopup="menu"
                onclick={event => ondirectorymenu?.(event, entry.path)}
                oncontextmenu={event => ondirectorymenu?.(event, entry.path)}
                onkeydown={event => { if (isContextMenuKey(event)) ondirectorymenu?.(event, entry.path) }}>
                {@render directoryContents()}
              </button>
            {:else}
              <div class="directory" title={entry.path}>{@render directoryContents()}</div>
            {/if}
          {:else}
            <div class="grow">{@render row(entry.file, entry.label)}</div>
          {/if}
          <CopyButton value={entry.path} label="相対パス" {copyText} />
        </div>
      </div>
    {/each}
  </div>
</div>

<style>
  .tree-window { overflow-x: clip; position: absolute; inset-inline: 0; }
  .tree-row { position: absolute; inset-inline: 0; padding-inline-start: var(--gutter); }
  .tree-row::before {
    --guide-offset: 4px;
    --guide: #202020;
    --guide-highlight: #373737;
    content: ''; position: absolute; inset-block: 0; inset-inline-start: 0;
    width: var(--gutter); pointer-events: none;
    background:
      linear-gradient(var(--guide-highlight), var(--guide-highlight))
        calc(var(--highlight, -5px) + var(--guide-offset)) 0 / 1px 100% no-repeat,
      repeating-linear-gradient(to right,
        transparent 0 var(--guide-offset),
        var(--guide) var(--guide-offset) calc(var(--guide-offset) + 1px),
        transparent calc(var(--guide-offset) + 1px) var(--indent));
  }
  .tree-entry { gap: 0; padding-inline-end: 4px; }
  .directory {
    flex: 1; min-width: 0; display: flex; align-items: center; gap: 4px; min-height: 24px;
    padding-inline: 6px 8px; color: var(--muted);
  }
  button.directory { width: 100%; height: 24px; text-align: left; border-radius: 2px; }
  .directory :global(svg) { flex: none; }
</style>
