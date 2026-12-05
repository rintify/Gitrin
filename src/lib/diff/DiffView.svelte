<script module lang="ts">
  import { get, writable } from 'svelte/store'

  const wrapPreferenceKey = 'gitrin.diff.wrap'
  const wrapPreference = writable(true, set => {
    try {
      set(localStorage.getItem(wrapPreferenceKey) !== 'off')
    } catch (error) {
      console.warn('差分の折り返し設定を読み込めませんでした', error)
    }

    function sync(event: StorageEvent) {
      if (event.key === wrapPreferenceKey || event.key === null) set(event.newValue !== 'off')
    }
    window.addEventListener('storage', sync)
    return () => window.removeEventListener('storage', sync)
  })
</script>

<script lang="ts">
  import { onMount, tick, untrack, type Snippet } from 'svelte'
  import DiffWorker from './diff.worker?worker'
  import type { ConflictControl, ConflictInput, DiffInput, DiffRequest, DiffResponse, DiffRow, DiffSection, DiffSlice, DiffSummary } from './diffModel'
  import type { DiffLine } from './diff'
  import { fileStatus, hunkHeading, submoduleReference } from './diffDisplay'
  import { diffRowLayout } from './diffRowLayout'
  import MediaDiff from './MediaDiff.svelte'
  import type { MediaPreview } from './media'
  import type { LineSelection, StageState } from '../changes/linePlan'
  import Icon from '../ui/Icon.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade, fadeView, slideView } from '../ui/motion'
  import { pendingUnavailable, reasonOf, unavailable as disabledFor, type Reason } from '../ui/unavailable'

  let { patch = '', sections, planned = [], busy, fileKey = '', media, onstage, loadContext, conflict, renderControl }: {
    patch?: string; sections?: DiffSection[]; planned?: LineSelection; busy?: Reason
    fileKey?: string
    /** Shows the before and after files instead of the text diff, with a button to switch back. */
    media?: MediaPreview
    onstage?: (section: DiffSection, indexes: number[], state: StageState) => void
    loadContext?: () => Promise<string | null>
    conflict?: ConflictInput
    renderControl?: Snippet<[ConflictControl, Reason]>
  } = $props()

  const rowHeight = 26
  let worker = $state<Worker>()
  let viewport = $state<HTMLDivElement>()
  let content = $state<HTMLDivElement>()
  let scroller = $state<HTMLDivElement>()
  let lines = $state<HTMLDivElement>()
  let scroll = $state(0)
  let atEnd = false
  let height = $state(0)
  let width = $state(0)
  let readyId = $state(0)
  let generation = 0
  let rendering = $state(true)
  let fullFile = $state<string | null>(null)
  const expanded = $derived(fullFile === fileKey)
  let contextError = $state('')
  let unavailable = $state(false)
  let summary = $state.raw<DiffSummary>({ total: 0, selectable: false, expandable: false, counts: { add: 0, remove: 0 } })
  let slice = $state.raw<DiffSlice>({ first: 0, rows: [] })
  let wrapped = $state(get(wrapPreference))
  let layout = $state.raw<ReturnType<typeof diffRowLayout>>()
  let measuredWidth = 0
  const top = $derived(layout?.rowAt(scroll) ?? Math.floor(scroll / rowHeight))
  const visible = $derived(Math.ceil(height / rowHeight))
  const pending = $derived(reasonOf(busy, rendering && '差分を表示中です'))
  let textView = $state<string>()
  const showMedia = $derived(!!media && !conflict && textView !== fileKey)
  const hasCounts = $derived(!showMedia && !conflict && !!sections && (summary.counts.add > 0 || summary.counts.remove > 0))
  const canExpand = $derived(!showMedia && summary.expandable && (!!conflict || (!!loadContext && !unavailable)))
  let lastView = ''
  let requestedKey: string | undefined
  let readyKey: string | undefined
  const crossfade = createViewCrossfade()

  function send(request: DiffRequest) { worker?.postMessage(request) }
  function offsetAt(index: number) { return layout?.offsetAt(index) ?? index * rowHeight }
  function offsetInRow(index: number) { return scroll - offsetAt(index) }

  function readScroll(element: HTMLDivElement) {
    scroll = element.scrollTop
    atEnd = scroll > 0 && element.scrollHeight - element.clientHeight - scroll <= 1
  }

  function restoreScroll(target: number, left?: number) {
    const element = scroller
    scroll = target
    void tick().then(() => {
      if (!element || scroller !== element || scroll !== target) return
      element.scrollTop = target
      if (left !== undefined) element.scrollLeft = left
      readScroll(element)
    })
  }

  function sameRow(a: DiffRow, b: DiffRow) {
    if (a.key !== b.key) return false
    if ('line' in a && 'line' in b) {
      return a.line.text === b.line.text && a.line.kind === b.line.kind && a.line.old === b.line.old && a.line.next === b.line.next &&
        a.adopted === b.adopted
    }
    if ('message' in a && 'message' in b) return a.message === b.message && a.tone === b.tone
    if ('control' in a && 'control' in b) {
      return a.control.markers[0] === b.control.markers[0] && a.control.markers[1] === b.control.markers[1] &&
        a.control.choice === b.control.choice && a.control.choosing === b.control.choosing
    }
    return false
  }

  onMount(() => {
    const instance = new DiffWorker()
    instance.onmessage = ({ data }: MessageEvent<DiffResponse>) => {
      if (data.kind === 'ready') {
        if (data.id !== generation) return
        const changedFile = readyKey !== requestedKey
        const followAnchor = changedFile || top === data.previousTop
        const anchor = followAnchor ? data.top : Math.min(top, Math.max(0, data.summary.total - 1))
        const offset = changedFile ? 0 : offsetInRow(top)
        const oldLeft = scroller?.scrollLeft ?? 0
        const changed = changedFile || slice.first !== data.slice.first || slice.rows.length !== data.slice.rows.length ||
          slice.rows.some((row, index) => !sameRow(row, data.slice.rows[index]))
        const present = () => {
          readyKey = requestedKey
          readyId = data.id
          summary = data.summary
          slice = data.slice
          rendering = false
          if (wrapped) {
            layout = diffRowLayout(data.summary.total, rowHeight)
            measuredWidth = 0
          }
          if (changedFile || followAnchor || wrapped) {
            const target = changedFile ? 0 : offsetAt(anchor) + Math.min(offset, rowHeight - 1)
            restoreScroll(target, changedFile || wrapped ? 0 : oldLeft)
          }
        }
        if (changed && followAnchor) crossfade(viewport, content, present, changedFile)
        else present()
      } else if (data.id === readyId) {
        if (data.kind === 'view') slice = data.slice
        else if (!pending) stage(data.action.state, data.action.indexes)
      }
    }
    instance.onerror = () => {
      readyId = 0
      rendering = false
      contextError = '差分を読み込めませんでした'
    }
    worker = instance
    return () => instance.terminate()
  })

  $effect(() => {
    if (!worker) return
    const key = fileKey
    if (requestedKey !== key) {
      requestedKey = key
      fullFile = null
      unavailable = false
      contextError = ''
    }
    const source = conflict
    const input: DiffInput = source ? { conflict: source, expanded }
      : { patch, sections, planned: planned === 'all' ? 'all' : [...planned], context: null }
    const loader = expanded && !source ? loadContext : undefined
    const id = ++generation
    let active = true
    rendering = true

    function prepare(context: string | null) {
      const next: DiffInput = 'conflict' in input ? input : { ...input, context }
      const sameFile = key === readyKey
      send({ kind: 'prepare', id, input: next, previous: sameFile ? readyId : 0, top: sameFile ? top : 0, visible })
    }

    if (!loader) untrack(() => prepare(null))
    else void untrack(loader).then(context => {
      if (!active) return
      if (context === null) {
        unavailable = true
        contextError = 'このファイルの全行はテキストとして表示できません'
        fullFile = null
      } else prepare(context)
    }).catch(error => {
      if (active) {
        contextError = String(error)
        fullFile = null
      }
    })
    return () => { active = false }
  })

  $effect(() => {
    const id = readyId
    const start = top
    const end = start + visible
    if (!id || (slice.first <= Math.max(0, start - 6)
      && slice.first + slice.rows.length >= Math.min(summary.total, end + 8))) return
    const key = [id, start, visible].join('/')
    if (key === lastView) return
    lastView = key
    send({ kind: 'view', id, top: start, visible })
  })

  $effect(() => {
    const element = lines
    const { first } = slice
    const availableWidth = width
    if (!wrapped || !element || !availableWidth) return
    const frame = requestAnimationFrame(() => {
      if (!layout) return
      const anchor = top
      const offset = offsetInRow(anchor)
      const resized = availableWidth !== measuredWidth
      const next = resized ? diffRowLayout(summary.total, rowHeight) : layout
      measuredWidth = availableWidth
      let changed = resized
      for (const [index, row] of Array.from(element.children).entries()) {
        if (row instanceof HTMLElement && row.offsetHeight) {
          if (next.measure(first + index, row.offsetHeight)) changed = true
        }
      }
      if (changed) {
        layout = { ...next }
        const target = atEnd ? Math.max(0, next.offsetAt(summary.total) - height)
          : next.offsetAt(anchor) + Math.min(offset, next.heightAt(anchor) - 1)
        restoreScroll(target)
      }
    })
    return () => cancelAnimationFrame(frame)
  })

  export function expansion() {
    return canExpand ? { expanded, rendering, toggle } : undefined
  }

  export function wrapping() {
    return summary.total && !showMedia ? { wrapped, toggle: toggleWrap } : undefined
  }

  export function mediaView() {
    return media && !conflict ? { kind: media.type.kind, shown: showMedia, toggle: toggleMedia } : undefined
  }

  function toggleMedia() {
    const next = showMedia ? fileKey : undefined
    crossfade(viewport, content, () => { textView = next })
  }

  $effect.pre(() => {
    const next = $wrapPreference
    untrack(() => applyWrap(next))
  })

  function toggleWrap() {
    const next = !$wrapPreference
    wrapPreference.set(next)
    try {
      localStorage.setItem(wrapPreferenceKey, next ? 'on' : 'off')
    } catch (error) {
      console.warn('差分の折り返し設定を保存できませんでした', error)
    }
  }

  function applyWrap(next: boolean) {
    if (wrapped === next) return
    const anchor = top
    const offset = offsetInRow(anchor)
    crossfade(viewport, content, () => {
      wrapped = next
      layout = wrapped ? diffRowLayout(summary.total, rowHeight) : undefined
      measuredWidth = 0
      restoreScroll(offsetAt(anchor) + Math.min(offset, rowHeight - 1), wrapped ? 0 : undefined)
    })
  }

  function toggle() {
    if (rendering || !canExpand) return
    contextError = ''
    fullFile = expanded ? null : fileKey
  }

  const actionLabel = { staged: 'Unstage', planned: 'ステージ予定から外す', unstaged: 'Stage' }

  function stage(state: StageState, indexes: number[]) {
    if (pending) return
    const section = sections?.find(section => section.staged === (state === 'staged'))
    if (section) onstage?.(section, indexes, state)
  }
</script>

{#if hasCounts || contextError}
  <div class="diff-summary" transition:slideView>
    {#if hasCounts}
      <span class="line-counts" aria-label={summary.counts.add + ' 行追加、' + summary.counts.remove + ' 行削除'}>+{summary.counts.add} <span>−{summary.counts.remove}</span></span>
    {/if}
    {#if contextError}<span class="diff-error" role="alert">{contextError}</span>{/if}
  </div>
{/if}
<div class="diff-viewport motion-region" bind:this={viewport}>
<LoadingSpinner pending={rendering && !showMedia} label="差分を表示中" />
<div class="diff-content" bind:this={content}>
{#if showMedia && media}
  {#key fileKey}<MediaDiff preview={media} />{/key}
{:else if summary.total}
  <div class="patch-scroll" class:wrapped bind:this={scroller} bind:clientHeight={height} bind:clientWidth={width}
    onscroll={event => readScroll(event.currentTarget)}>
    <div class="patch-lines" bind:this={lines} class:selectable={summary.selectable} style:padding-top={offsetAt(slice.first) + 'px'}
      style:padding-bottom={offsetAt(summary.total) - offsetAt(slice.first + slice.rows.length) + 'px'}>
      {#each slice.rows as row (row.key)}
        {#if 'control' in row}
          <div class="patch-line hunk diff-control" style:max-width={width ? width + 'px' : undefined}>
            {@render renderControl?.(row.control, pending)}
          </div>
        {:else if 'message' in row}
          <div class="patch-line diff-message copyable" class:muted={!row.tone} class:remove={row.tone === 'remove'}>{row.message}</div>
        {:else}
          {@const { line, state, hunk, adopted } = row}
          {@const status = line.kind === 'meta' ? fileStatus(line.text) : undefined}
          <div class="patch-line {line.kind}" class:adopted class:file-status={status} class:tone-add={status?.tone === 'add'}
            class:tone-remove={status?.tone === 'remove'} style:max-width={status && width ? width + 'px' : undefined}
            data-tooltip={status || line.kind === 'hunk' || line.submodule ? line.text : undefined}>
            {#if status}
              <Icon name={status.icon} size={14} />
              <span class="file-status-label">{status.label}</span>
              {#if status.path}
                <span class="truncate copyable">{status.path.name}</span>
                {#if status.path.directory}<span class="status-directory truncate muted copyable">{status.path.directory}</span>{/if}
              {:else if status.detail}
                <span class="truncate muted copyable">{status.detail}</span>
              {/if}
            {:else if line.kind === 'hunk'}
              {@const heading = hunkHeading(line.text)}
              <span class="copyable">{heading.label}</span>
              {#if heading.section}<code class="copyable">{heading.section}</code>{/if}
            {:else}
              {#if summary.selectable}
                {#if hunk}
                  {@const action = 'この塊を ' + actionLabel[hunk.state]}
                  <button type="button" class="hunk-gutter" class:planned={!!hunk.checked && !hunk.hasStaged} role="checkbox" aria-checked={hunk.checked}
                    {...pendingUnavailable(pending)} aria-label={action} data-tooltip={action}
                    onclick={() => { if (!pending) send({ kind: 'hunk', id: readyId, key: row.key }) }}>
                    {#if hunk.checked}<span transition:fadeView><Icon name={hunk.checked === 'mixed' ? 'minus' : 'check'} size={17} /></span>{/if}
                  </button>
                {:else}
                  <span class="hunk-gutter"></span>
                {/if}
              {/if}
              {#if state !== undefined}
                {@const action = row.staged === undefined ? 'ファイル単位で操作' : actionLabel[state]}
                <button type="button" class="line-gutter" class:planned={state === 'planned'} role="checkbox" aria-checked={state !== 'unstaged'}
                  {...row.staged === undefined ? disabledFor('この行はファイル単位でだけ操作できます') : pendingUnavailable(pending)}
                  aria-label={(line.kind === 'add' ? '追加行 ' : '削除行 ') + (line.next ?? line.old ?? '（インデックスのみ）') + ' を ' + action}
                  data-tooltip={action} onclick={() => stage(state, [line.index])}>
                  <span class="line-check">{#if state !== 'unstaged'}<span transition:fadeView><Icon name="check" size={17} /></span>{/if}</span>
                  {@render numbers(line)}
                </button>
              {:else}
                <span class="line-gutter">
                  {#if summary.selectable}<span class="line-check"></span>{/if}
                  {@render numbers(line)}
                </span>
              {/if}
              <span class="line-sign" aria-hidden="true">{line.kind === 'add' ? '+' : line.kind === 'remove' ? '−' : ''}</span>
              {#if line.kind === 'no-newline'}
                <span class="newline-marker"><Icon name="noNewline" size={16} />ファイル末尾に改行なし</span>
              {:else}
                <code class="copyable" class:long-line={line.text.length > 256 * 1024}>{line.submodule ? submoduleReference(line.text) : line.text.slice(1)}</code>
              {/if}
            {/if}
          </div>
        {/if}
      {/each}
    </div>
  </div>
{:else if readyId || !rendering}
  <div class="empty compact">表示できるテキスト差分はありません</div>
{/if}
</div>
</div>

{#snippet numbers(line: DiffLine)}
  <span class="number">{line.old ?? ''}</span><span class="number">{line.next ?? ''}</span>
{/snippet}

<style>
  .diff-viewport, .diff-content { flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column; }
  .patch-scroll { flex: 1; min-height: 0; overflow: auto; overflow-anchor: none; background: #000; }
  .patch-lines { --number-width: 39px; --pick-width: 25px; min-width: 100%; width: max-content; }
  .patch-line { display: flex; align-items: center; height: 26px; white-space: pre; font: 12px var(--mono); color: var(--text); }
  .patch-line code { padding: 0 16px 0 3px; }
  .wrapped { scrollbar-gutter: stable; }
  .wrapped .patch-lines { width: 100%; }
  .wrapped .patch-line:has(> .line-sign) { height: auto; min-height: 26px; align-items: stretch; }
  /* Use the remaining row width without measuring the full unwrapped text first. */
  .wrapped .patch-line:has(> .line-sign) > code { flex: 1 1 0; }
  .wrapped .patch-line:has(> .line-sign) > code, .wrapped .diff-message {
    min-width: 0; white-space: pre-wrap; overflow-wrap: anywhere; line-height: 18px; padding-block: 4px;
  }
  /* WebKit can measure the advances of system monospace fonts without shaping each slice. */
  .wrapped .patch-line > code.long-line { font-family: Menlo, var(--mono); }
  .wrapped .diff-message { height: auto; min-height: 26px; }
  .wrapped .line-gutter, .wrapped .hunk-gutter { height: auto; align-items: start; }
  .wrapped .line-gutter > span, .wrapped .hunk-gutter > span { display: grid; align-items: center; height: 26px; }
  .wrapped .line-gutter > .number { display: flex; }
  .wrapped .line-sign { line-height: 26px; }
  .wrapped .hunk > code { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .context { color: #bdbdbd; }
  .adopted { background: var(--diff-add-selected); color: var(--text); }
  .adopted .line-sign { box-shadow: inset 2px 0 var(--color-add); }
  .add { background: var(--diff-add); }
  .remove { background: var(--diff-remove); }
  .add .line-sign { color: var(--color-add); }
  .remove .line-sign { color: var(--color-remove); }
  .hunk { background: var(--surface); border-block: 1px solid var(--line); color: var(--muted); padding-left: 10px; gap: 9px; font: 12px var(--sans); }
  .diff-control { position: sticky; left: 0; padding-right: 10px; }
  .file-status { position: sticky; left: 0; gap: 7px; padding: 0 10px; background: var(--surface); font: 12px var(--sans); }
  .file-status.tone-add { background: var(--diff-add); color: var(--color-add); }
  .file-status.tone-remove { background: var(--diff-remove); color: var(--color-remove); }
  .file-status:not(.tone-add, .tone-remove) .file-status-label,
  .file-status:not(.tone-add, .tone-remove) > :global(svg) { color: var(--color-change); }
  .file-status > :global(svg), .file-status-label { flex: none; }
  .file-status-label { font-weight: 650; }
  .status-directory { flex: 1; }
  .newline-marker { display: inline-flex; align-items: center; gap: 6px; padding: 0 16px 0 3px; color: var(--accent); font: 12px var(--sans); }
  .number {
    height: 100%; display: flex; align-items: center; justify-content: flex-end;
    padding-right: 7px; border-right: 1px solid #ffffff18; font-size: 11px;
  }
  .line-sign { width: 20px; flex: 0 0 20px; text-align: center; }
  .line-gutter {
    display: grid; flex: none; align-items: center; height: 100%; min-height: 0;
    padding: 0; border-radius: 0; gap: 0; font: inherit;
    grid-template-columns: repeat(2, var(--number-width));
    width: calc(2 * var(--number-width)); background: #191d22; color: #adb6c0;
  }
  .selectable .line-gutter {
    grid-template-columns: var(--pick-width) repeat(2, var(--number-width));
    width: calc(var(--pick-width) + 2 * var(--number-width));
  }
  .hunk-gutter {
    display: grid; place-items: center; flex: 0 0 var(--pick-width); height: 100%; min-height: 0;
    padding: 0; border-radius: 0; background: #252a30; color: #fff;
    border-right: 1px solid #ffffff18;
  }
  button.hunk-gutter:hover:not([aria-disabled="true"]) { background: #2d4158; }
  button.hunk-gutter:not(.planned)[aria-checked="true"], button.hunk-gutter:not(.planned)[aria-checked="mixed"] { background: #005bbf; }
  button.hunk-gutter:not(.planned)[aria-checked="true"]:hover:not([aria-disabled="true"]),
  button.hunk-gutter:not(.planned)[aria-checked="mixed"]:hover:not([aria-disabled="true"]) { background: #096ccb; }
  .planned .line-check, button.hunk-gutter.planned { color: #909090; }
  .line-check { display: grid; place-items: center; }
  .line-check :global(svg), .hunk-gutter :global(svg) { stroke-width: 3; }
  button.line-gutter:hover:not([aria-disabled="true"]) { background: #2d4158; color: #fff; }
  button.line-gutter:not(.planned)[aria-checked="true"] { background: #064682; color: #fff; }
  button.line-gutter:hover:not([aria-disabled="true"]) .number,
  button.line-gutter:not(.planned)[aria-checked="true"] .number { color: var(--text-strong); }
  button.line-gutter:not(.planned)[aria-checked="true"]:hover:not([aria-disabled="true"]) { background: #105694; }
  .diff-message { padding: 0 10px; }
  .diff-summary { min-height: 32px; padding: 2px 8px 2px 14px; border-bottom: 1px solid var(--line); display: flex; align-items: center; gap: 10px; }
  .diff-error { color: var(--muted); font-size: 11px; overflow-wrap: anywhere; }
  .line-counts { color: var(--color-add); font: 11px var(--mono); white-space: nowrap; }
  .line-counts span { margin-left: 6px; color: var(--color-remove); }
</style>
