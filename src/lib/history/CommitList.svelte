<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte'
  import { Tween } from 'svelte/motion'
  import * as api from '../api'
  import type { Commit, Search, Snapshot } from '../api'
  import { copyShortcut, type CopyText } from '../clipboard'
  import { isContextMenuKey } from '../ui/contextMenu.svelte'
  import Avatar from '../ui/Avatar.svelte'
  import Icon from '../ui/Icon.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade, fadeView, motionDuration, reducedMotion, slideView } from '../ui/motion'
  import { remoteTipKey } from '../repositoryRefs'

  let { visible, tip, snapshot, communication, copyText, report, search, historyStartRequest = 0, pushing = false,
    aiOids, onready, onselection, onopen, onmenu, closeMenu, menu, waiting = $bindable(false) }: {
    visible: boolean; tip: string | null; snapshot: Snapshot; communication: boolean; copyText: CopyText
    report: (error: unknown) => void; search?: Search; historyStartRequest?: number; pushing?: boolean; aiOids?: Set<string>
    onready?: (root: string) => void; onselection?: (range: Commit[], cursorOid: string | null) => void; onopen?: (commit: Commit) => void
    onmenu?: (event: MouseEvent | KeyboardEvent, commit: Commit, beforeOpen: () => void) => void
    closeMenu?: () => void; menu?: { item: Commit; anchor?: Element | null } | null; waiting?: boolean
  } = $props()
  let items = $state.raw<Commit[]>([])
  let next = $state<number | null>(null)
  let loading = $state(false)
  let searchError = $state('')
  let replacing = $state(false)
  let started = $state(false)
  let generation = 0
  onDestroy(() => { generation++ })
  let anchor = $state(-1)
  let cursor = $state(-1)
  let list = $state<HTMLDivElement>()
  let listRegion = $state<HTMLDivElement>()
  let scroll = $state(0)
  let height = $state(0)
  let key = ''
  let filterKey = ''
  let handledStartRequest = 0
  const crossfade = createViewCrossfade()
  let now = $state(Date.now())
  const rowHeight = 44
  const first = $derived(Math.max(0, Math.floor(scroll / rowHeight) - 6))
  const end = $derived(Math.min(items.length, first + Math.ceil(height / rowHeight) + 14))
  const selected = $derived(items[cursor]?.oid ?? null)
  const remoteTips = $derived(remoteTipKey(snapshot.branches))
  // Without remote refs every commit is local. Until the first result arrives, status is unknown.
  let unpushed = $state.raw<Set<string> | 'all'>()
  let fadingMarks = $state.raw(new Set<string>())
  const markOpacity = new Tween(0, { duration: motionDuration })

  function isUnpushed(oid: string) {
    return unpushed === 'all' || unpushed?.has(oid) === true
  }

  function updateUnpushed(next: Set<string>) {
    const removed = items.slice(first, end).filter(({ oid }) => isUnpushed(oid) && !next.has(oid))
    unpushed = next
    if (!removed.length) return
    fadingMarks = new Set(removed.map(commit => commit.oid))
    void markOpacity.set(1, { duration: 0 })
    void markOpacity.set(0, { duration: reducedMotion() ? 0 : motionDuration })
  }
  const lower = $derived(Math.min(anchor, cursor))
  const upper = $derived(Math.max(anchor, cursor))
  const range = $derived(cursor < 0 ? [] : items.slice(lower, upper + 1))
  $effect(() => {
    const commits = range
    const oid = selected
    untrack(() => onselection?.(commits, oid))
  })
  $effect(() => { waiting = replacing && !items.length })
  $effect(() => {
    if (!visible) return
    now = Date.now()
    const timer = setInterval(() => { now = Date.now() }, 30_000)
    return () => clearInterval(timer)
  })

  function relativeTime(date: string) {
    const minutes = Math.floor((now - Date.parse(date)) / 60_000)
    if (!Number.isFinite(minutes)) return ''
    if (minutes < 1) return 'たった今'
    if (minutes < 60) return minutes + '分前'
    const hours = Math.floor(minutes / 60)
    if (hours < 24) return hours + '時間前'
    const days = Math.floor(hours / 24)
    if (days < 30) return days + '日前'
    if (days < 365) return Math.min(11, Math.floor(days / 30)) + 'ヶ月前'
    return Math.floor(days / 365) + '年前'
  }

  $effect(() => {
    if (!visible) return
    const head = tip
    const refs = remoteTips
    if (!head || !refs) { unpushed = head ? 'all' : undefined; return }
    let active = true
    void api.unpushedCommits(head).then(oids => {
      if (active) updateUnpushed(new Set(oids))
    }).catch(error => { if (active) report(error) })
    return () => { active = false }
  })

  $effect(() => {
    if (!visible) closeMenu?.()
  })

  $effect(() => {
    if (!visible) return
    const filter = search?.query ? search : null
    const mode = JSON.stringify(filter)
    const root = snapshot.root
    const startRequest = historyStartRequest
    const changed = JSON.stringify([tip, filter, root, startRequest])
    if (changed === key) return
    key = changed
    untrack(() => {
      const preservePosition = mode === filterKey && startRequest === handledStartRequest
      handledStartRequest = startRequest
      filterKey = mode
      closeMenu?.()
      searchError = ''
      replacing = true
      loading = true
      const token = ++generation
      void readPage(token, 0, tip, filter, { root, preservePosition })
    })
  })

  function load() {
    if (loading || replacing || !started || next === null) return
    const filter = search?.query ? search : null
    if (key !== JSON.stringify([tip, filter, snapshot.root, historyStartRequest])) return
    loading = true
    void readPage(generation, next, tip, filter)
  }

  async function readPage(token: number, offset: number, head: string | null, filter: Search | null,
    replacement?: { root: string; preservePosition: boolean }) {
    try {
      const page = head ? await api.history(head, offset, filter) : { commits: [], next: null }
      if (token !== generation) return
      if (replacement) {
        const { preservePosition } = replacement
        const index = preservePosition ? page.commits.findIndex(commit => commit.oid === selected) : -1
        const firstVisible = items[Math.floor(scroll / rowHeight)]?.oid
        const newTop = preservePosition ? page.commits.findIndex(commit => commit.oid === firstVisible) : -1
        const target = newTop < 0 ? 0 : newTop * rowHeight + scroll % rowHeight
        crossfade(listRegion, list, () => {
          items = page.commits
          anchor = cursor = -1
          if (items.length) choose(Math.max(0, index))
          scroll = target
          next = page.next
          started = true
          void tick().then(() => { if (list && token === generation) list.scrollTop = target })
        })
      } else {
        items = [...items, ...page.commits]
        next = page.next
      }
    } catch (error) {
      if (token === generation) {
        started = true
        next = null
        if (filter || onopen) searchError = String(error)
        else report(error)
      }
    } finally {
      if (token === generation) {
        loading = replacing = false
        if (replacement) onready?.(replacement.root)
      }
    }
  }

  function choose(index: number, extended = false) {
    if (!extended || anchor === -1) anchor = index
    cursor = index
  }

  function toggleMenu(event: MouseEvent | KeyboardEvent, index: number) {
    onmenu?.(event, items[index], () => { if (index < lower || index > upper) choose(index) })
  }

  async function rowKeys(event: KeyboardEvent, index: number) {
    if (copyShortcut(event)) {
      event.preventDefault()
      copyText(items[index].oid, 'SHA')
      return
    }
    if (onmenu && isContextMenuKey(event)) {
      toggleMenu(event, index)
      return
    }
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
    const nextIndex = index + (event.key === 'ArrowUp' ? -1 : 1)
    if (nextIndex < 0 || nextIndex >= items.length) return
    event.preventDefault()
    if (event.shiftKey && anchor === -1) anchor = index
    choose(nextIndex, event.shiftKey)
    await tick()
    list?.querySelector<HTMLButtonElement>(`[data-index="${nextIndex}"]`)?.focus()
  }

</script>

    <div class="commit-list-body loading-region motion-region" bind:this={listRegion} aria-busy={loading}>
      <LoadingSpinner pending={replacing} label="コミット履歴を読み込み中" />
      <div class="commit-scroll" bind:this={list} bind:clientHeight={height} onscroll={event => {
        const element = event.currentTarget
        scroll = element.scrollTop
        closeMenu?.()
        if (scroll + element.clientHeight >= element.scrollHeight - rowHeight * 10) void load()
      }}>
        {#if searchError}<div class="empty compact" role="alert" transition:slideView>{searchError}</div>{/if}
        {#if items.length}<div inert={replacing} style:padding-top={first * rowHeight + 'px'} style:padding-bottom={Math.max(0, items.length - end) * rowHeight + 'px'}>
          {#each items.slice(first, end) as commit, offset (commit.oid)}
            {@const index = first + offset}
            {@const chosen = index >= lower && index <= upper}
            {@const message = commit.title || 'メッセージなし'}
            {@const isLocal = isUnpushed(commit.oid)}
            {@const spinning = isLocal && pushing}
            {@const markLabel = isLocal ? spinning ? 'Push 中' : 'ローカルコミット' : undefined}
            <div class="commit-row" class:active={chosen} class:current={cursor === index} style:height={rowHeight + 'px'}>
              <button type="button" class="commit-main quiet"
                aria-pressed={chosen} aria-haspopup={onmenu ? 'menu' : undefined} aria-expanded={onmenu ? menu?.item.oid === commit.oid : undefined}
                data-index={index} title={message}
                data-copy-value={commit.oid} data-copy-label="SHA"
                onclick={event => {
                  event.currentTarget.focus({ preventScroll: true })
                  if (onopen) { choose(index); onopen(commit) }
                  else if (!event.shiftKey && (cursor === index || menu?.anchor === event.currentTarget)) toggleMenu(event, index)
                  else choose(index, event.shiftKey)
                }} oncontextmenu={event => toggleMenu(event, index)}
                onkeydown={event => rowKeys(event, index)} oncopy={event => copyText(commit.oid, 'SHA', event)}>
                <Avatar name={commit.author} online={communication && visible} />
                <span class="commit-description">
                  <span class="truncate">{message}</span>
                  <small class="truncate" title={commit.date}>{commit.author.replace(/ <[^<>]*>$/, '')} · {relativeTime(commit.date)}</small>
                </span>
                {#if visible && aiOids?.has(commit.oid)}
                  <span class="ai-icon" role="img" aria-label="AI がメッセージを処理中" title="AI がメッセージを処理中" transition:fadeView>
                    <Icon name="ai" size={14} />
                  </span>
                {/if}
                <span class="local-icon" class:local={isLocal} class:spinning title={markLabel}
                  style:opacity={!isLocal && fadingMarks.has(commit.oid) ? markOpacity.current : undefined}
                  role="img" aria-hidden={!isLocal} aria-label={markLabel}>
                  {#if spinning}<span class="spinner" transition:fadeView></span>{:else}<Icon name="local" size={12} />{/if}
                </span>
              </button>
            </div>
          {/each}
        </div>{/if}
        {#if next !== null}<button class="list-bottom quiet" disabled={loading} onclick={load} transition:fadeView>さらに読み込む
          <LoadingSpinner pending={loading} inline />
        </button>
        {:else if started && !items.length && !searchError}<div class="empty compact" transition:fadeView>コミットが見つかりません</div>{/if}
      </div>
    </div>

<style>
  .commit-list-body { min-height: 0; flex: 1; display: flex; }
  .commit-scroll { overflow: auto; flex: 1; padding-bottom: var(--history-list-bottom-space, 0px); }
  .commit-row { display: flex; align-items: center; }
  .ai-icon { flex: none; display: grid; place-items: center; color: var(--accent-hover); }
  .ai-icon :global(svg) { animation: ai-pulse 1.4s ease-in-out infinite alternate; }
  @keyframes ai-pulse { from { opacity: .45; transform: scale(.82); } to { opacity: 1; transform: scale(1); } }
  @media (prefers-reduced-motion: reduce) { .ai-icon :global(svg) { animation: none; } }
  .commit-row:hover { background: var(--surface); }
  .commit-row.active:hover { background: var(--selection-strong); }
  .commit-row.current { box-shadow: inset 2px 0 var(--accent); }
  .commit-main { flex: 1; height: 100%; gap: 9px; padding: 0 11px 0 12px; border-radius: 0; text-align: left; }
  .commit-main:hover:not(:disabled), .commit-main:active:not(:disabled) { background: transparent; }
  .commit-description { flex: 1; min-width: 0; display: grid; gap: 2px; }
  .commit-description small { color: var(--muted); font-size: 10px; font-weight: 400; }
  .local-icon {
    flex: 0 0 16px; height: 16px; display: grid; place-items: center; margin-left: auto;
    border-radius: 50%; background: var(--accent); color: var(--accent-ink);
    opacity: 0;
  }
  .local-icon > :global(*) { grid-area: 1 / 1; }
  .local-icon.spinning { background: transparent; }
  .local-icon.local { opacity: 1; transition: opacity var(--view-duration); }
  .list-bottom { margin: 10px; }
</style>
