<script module lang="ts">
  export type PulledHistory = { root: string; before: string; after: string }
</script>

<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte'
  import * as api from '../api'
  import type { Commit, Search, Snapshot } from '../api'
  import { copyShortcut, type CopyText } from '../clipboard'
  import { isContextMenuKey } from '../ui/contextMenu.svelte'
  import Avatar from '../ui/Avatar.svelte'
  import Icon from '../ui/Icon.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade, fadeView, reducedMotion, slideView, swipeRows } from '../ui/motion'
  import { remoteTipKey } from '../repositoryRefs'
  import { reasons, unavailable } from '../ui/unavailable'

  type HistoryRow = { commit: Commit; index: number }
  type PullWindow = { rows: HistoryRow[]; incoming: Set<string> }

  let { visible, tip, snapshot, communication, copyText, report, search, followTip = false, pushing = false,
    pulledHistory, aiOids, onready, onselection, onopen, onmenu, closeMenu, menu, waiting = $bindable(false) }: {
    visible: boolean; tip: string | null; snapshot: Snapshot; communication: boolean; copyText: CopyText
    report: (error: unknown) => void; search?: Search; followTip?: boolean; pushing?: boolean; aiOids?: Set<string>
    pulledHistory?: PulledHistory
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
  onDestroy(() => { generation++; stopPullAnimation() })
  let anchor = $state(-1)
  let cursor = $state(-1)
  let list = $state<HTMLDivElement>()
  let listRegion = $state<HTMLDivElement>()
  let scroll = $state(0)
  let height = $state(0)
  let key = ''
  let filterKey = ''
  let displayedTip: string | null = null
  let displayedKey = ''
  let pullWindow = $state.raw<PullWindow>()
  let pullAnimations: Animation[] = []
  const crossfade = createViewCrossfade()
  let now = $state(Date.now())
  const rowHeight = 44
  const first = $derived(Math.max(0, Math.floor(scroll / rowHeight) - 6))
  const end = $derived(Math.min(items.length, first + Math.ceil(height / rowHeight) + 14))
  const rows = $derived(pullWindow?.rows ?? items.slice(first, end).map((commit, offset) => ({ commit, index: first + offset })))
  const selected = $derived(items[cursor]?.oid ?? null)
  const remoteTips = $derived(remoteTipKey(snapshot.branches))
  // Without remote refs every commit is local. Until the first result arrives, status is unknown.
  let unpushed = $state.raw<Set<string> | 'all'>()
  let checkingAfterPush = $state(false)

  function isUnpushed(oid: string) {
    return unpushed === 'all' || unpushed?.has(oid) === true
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
    const inProgress = pushing
    // Keep spinning until the refreshed refs confirm which commits are still local.
    if (inProgress) {
      checkingAfterPush = true
      if (untrack(() => unpushed !== undefined)) return
    }
    if (!head || !refs) {
      unpushed = head ? 'all' : undefined
      checkingAfterPush = inProgress
      return
    }
    let active = true
    void api.unpushedCommits(head).then(oids => {
      if (active) unpushed = new Set(oids)
    }).catch(error => { if (active) report(error) })
      .finally(() => { if (active) checkingAfterPush = inProgress })
    return () => { active = false }
  })

  $effect(() => {
    if (!visible) {
      closeMenu?.()
      stopPullAnimation()
    }
  })

  $effect(() => {
    if (!visible) return
    const filter = search?.query ? search : null
    const mode = JSON.stringify(filter)
    const root = snapshot.root
    const head = tip
    const changed = JSON.stringify([head, filter, root])
    if (changed === key) return
    key = changed
    untrack(() => {
      stopPullAnimation()
      const preservePosition = mode === filterKey && !(followTip && !filter && head !== displayedTip)
      filterKey = mode
      closeMenu?.()
      searchError = ''
      replacing = true
      loading = true
      const token = ++generation
      void readPage(token, 0, head, filter, { root, preservePosition })
    })
  })

  function load() {
    if (loading || replacing || pullWindow || !started || next === null) return
    const filter = search?.query ? search : null
    if (key !== JSON.stringify([tip, filter, snapshot.root])) return
    loading = true
    void readPage(generation, next, tip, filter)
  }

  function pullPreview(commits: Commit[], root: string, head: string | null, filter: Search | null) {
    const pull = pulledHistory
    if (!pull || pull.root !== root || pull.after !== head || !visible || !height || reducedMotion() ||
        (filter && scroll > 0) || displayedKey !== JSON.stringify([pull.before, filter, root])) return

    // Keep at most one viewport of each kind. Any skipped new rows will be
    // below the viewport when the slots have reached their full height.
    const limit = Math.ceil(height / rowHeight)
    const previous = new Set(items.map(commit => commit.oid))
    const incoming = new Set<string>()
    const rows: HistoryRow[] = []
    let existing = 0
    for (const [index, commit] of commits.entries()) {
      if (previous.has(commit.oid)) {
        if (existing === limit) continue
        existing++
      } else {
        if (incoming.size === limit) continue
        incoming.add(commit.oid)
      }
      rows.push({ commit, index })
      if (existing === limit) break
    }
    if (!incoming.size) return
    // A full page of incoming commits can put every existing row on a later page.
    if (!existing && incoming.size === limit) {
      rows.push(...items.slice(0, limit).map(commit => ({ commit, index: -1 })))
    }
    return { rows, incoming }
  }

  function stopPullAnimation() {
    pullWindow = undefined
    for (const animation of pullAnimations) animation.cancel()
    pullAnimations = []
  }

  async function animatePull(preview: PullWindow) {
    await tick()
    if (pullWindow !== preview || !list) return
    const incoming = Array.from(list.querySelectorAll<HTMLElement>('.pull-slot')).reverse()
    pullAnimations = swipeRows(incoming, 200, 'in', rowHeight)
    await Promise.allSettled(pullAnimations.map(animation => animation.finished))
    if (pullWindow === preview) stopPullAnimation()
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
        const preview = pullPreview(page.commits, replacement.root, head, filter)
        const target = preview || newTop < 0 ? 0 : newTop * rowHeight + scroll % rowHeight
        const update = () => {
          displayedTip = head
          displayedKey = key
          items = page.commits
          pullWindow = preview
          anchor = cursor = -1
          if (items.length) choose(Math.max(0, index))
          scroll = target
          next = page.next
          started = true
          void tick().then(() => { if (list && token === generation) list.scrollTop = target })
        }
        if (preview) {
          update()
          void animatePull(preview)
        } else crossfade(listRegion, list, update)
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
      <div class="commit-scroll" class:pulling={pullWindow !== undefined} style:--commit-row-height={rowHeight + 'px'}
        bind:this={list} bind:clientHeight={height} onscroll={event => {
        const element = event.currentTarget
        scroll = element.scrollTop
        if (scroll > 0 && pullWindow) stopPullAnimation()
        closeMenu?.()
        if (scroll + element.clientHeight >= element.scrollHeight - rowHeight * 10) void load()
      }}>
        {#if searchError}<div class="empty compact" role="alert" transition:slideView>{searchError}</div>{/if}
        {#if items.length}<div inert={replacing || !!pullWindow}
          style:padding-top={(pullWindow ? 0 : first) * rowHeight + 'px'}
          style:padding-bottom={Math.max(0, items.length - (pullWindow?.rows.length ?? end)) * rowHeight + 'px'}>
          {#each rows as { commit, index } (commit.oid)}
            {@const chosen = index >= 0 && index >= lower && index <= upper}
            {@const message = commit.title || 'メッセージなし'}
            {@const isLocal = isUnpushed(commit.oid)}
            {@const spinning = isLocal && (pushing || checkingAfterPush)}
            {@const markLabel = isLocal ? spinning ? 'Push 中' : 'ローカルコミット' : undefined}
            <div class="commit-row" class:pull-slot={pullWindow?.incoming.has(commit.oid)}
              class:active={chosen} class:current={chosen && cursor === index}>
              <button type="button" class="commit-main quiet"
                aria-pressed={chosen} aria-haspopup={onmenu ? 'menu' : undefined} aria-expanded={onmenu ? menu?.item.oid === commit.oid : undefined}
                data-index={index} data-tooltip={message}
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
                  <small class="truncate" data-tooltip={commit.date}>{commit.author.replace(/ <[^<>]*>$/, '')} · {relativeTime(commit.date)}</small>
                </span>
                {#if visible && aiOids?.has(commit.oid)}
                  <span class="ai-icon" role="img" aria-label="AI がメッセージを処理中" data-tooltip="AI がメッセージを処理中" transition:fadeView>
                    <Icon name="ai" size={14} />
                  </span>
                {/if}
                <span class="local-status" data-tooltip={markLabel} role="img" aria-hidden={!isLocal} aria-label={markLabel}>
                  {#if spinning}<span class="spinner" transition:fadeView></span>
                  {:else if isLocal}<span class="local-icon" transition:fadeView><Icon name="local" size={12} /></span>{/if}
                </span>
              </button>
            </div>
          {/each}
        </div>{/if}
        {#if next !== null}<button class="list-bottom quiet" {...unavailable(loading && reasons.loading)} onclick={load} transition:fadeView>さらに読み込む
          <LoadingSpinner pending={loading} inline />
        </button>
        {:else if started && !items.length && !searchError}<div class="empty compact" transition:fadeView>コミットが見つかりません</div>{/if}
      </div>
    </div>

<style>
  .commit-list-body { min-height: 0; flex: 1; display: flex; }
  .commit-scroll { overflow: auto; flex: 1; padding-bottom: var(--history-list-bottom-space, 0px); }
  .commit-scroll.pulling { overflow-x: hidden; overflow-anchor: none; }
  .commit-row { display: flex; align-items: center; height: var(--commit-row-height); }
  .pull-slot { overflow: clip; align-items: start; }
  .ai-icon { flex: none; display: grid; place-items: center; color: var(--accent-hover); }
  .ai-icon :global(svg) { animation: ai-pulse 1.4s ease-in-out infinite alternate; }
  @keyframes ai-pulse { from { opacity: .45; transform: scale(.82); } to { opacity: 1; transform: scale(1); } }
  @media (prefers-reduced-motion: reduce) { .ai-icon :global(svg) { animation: none; } }
  .commit-row:hover { background: var(--surface); }
  .commit-row.active:hover { background: var(--selection-strong); }
  .commit-row.current { box-shadow: inset 2px 0 var(--accent); }
  .commit-main { flex: 1; height: var(--commit-row-height); gap: 9px; padding: 0 11px 0 12px; border-radius: 0; text-align: left; }
  .commit-main:hover:not(:disabled), .commit-main:active:not(:disabled) { background: transparent; }
  .commit-description { flex: 1; min-width: 0; display: grid; gap: 2px; }
  .commit-description small { color: var(--muted); font-size: 10px; font-weight: 400; }
  .local-status {
    flex: 0 0 16px; height: 16px; display: grid; place-items: center; margin-left: auto;
  }
  .local-status > * { grid-area: 1 / 1; }
  .local-icon {
    width: 16px; height: 16px; display: grid; place-items: center;
    border-radius: 50%; background: var(--accent); color: var(--accent-ink);
  }
  .list-bottom { margin: 10px; }
</style>
