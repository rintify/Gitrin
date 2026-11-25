<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { Tween } from 'svelte/motion'
  import * as api from '../api'
  import type { Action, Commit, Draft, HistoryTarget, Search, Snapshot } from '../api'
  import { copyMenuItem, copyShortcut, type CopyText } from '../clipboard'
  import { askConfirm, commitDialog } from '../ui/dialog'
  import CommitInspector from '../commits/CommitInspector.svelte'
  import Avatar from '../ui/Avatar.svelte'
  import Icon from '../ui/Icon.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade, fadeView, motionDuration, reducedMotion, slideView } from '../ui/motion'
  import { remoteTipKey } from '../repositoryRefs'
  import { createContextMenu, isContextMenuKey } from '../ui/contextMenu.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'

  let { visible, pushing, communication, search, historyStartRequest, aiOids, onsearch, onsearchpath, onclearsearch, snapshot, draft, busy, run, report, copyText, onlocate, onready }: {
    visible: boolean; pushing: boolean; communication: boolean; search: Search; historyStartRequest: number
    aiOids: Set<string>
    onsearch: (event: MouseEvent & { currentTarget: HTMLButtonElement }) => void
    onsearchpath: (path: string) => void; onclearsearch: () => void
    snapshot: Snapshot; draft: Draft; busy: boolean; run: (action: Action) => Promise<boolean>
    report: (error: unknown) => void; copyText: CopyText; onlocate: (oid: string) => void; onready: (root: string) => void
  } = $props()
  let items = $state.raw<Commit[]>([])
  let next = $state<number | null>(null)
  let loading = $state(false)
  let searchError = $state('')
  let searchButton: HTMLButtonElement
  let replacing = $state(false)
  let started = $state(false)
  let generation = 0
  let anchor = $state(-1)
  let cursor = $state(-1)
  const contextMenu = createContextMenu<Commit>()
  const menu = $derived(contextMenu.current)
  let permission = $state<{ oid: string; reason: string } | null>(null)
  let parent = $state(0)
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
  const tip = $derived(snapshot.head)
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
  const historyRange = $derived(range.length >= 2
    ? { oldest: range[range.length - 1].oid, newest: range[0].oid } : null)
  const squashable = $derived(Boolean(snapshot.branch && snapshot.head && historyRange &&
    range.every((commit, index) => commit.parents.length <= 1 &&
      (index === 0 || range[index - 1].parents[0] === commit.oid))))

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
    const oid = selected
    remoteTips
    permission = null
    if (!visible || !oid || !snapshot.branch) return
    let active = true
    api.checkHistoryRewrite(oid).then(
      () => { if (active) permission = { oid, reason: '' } },
      error => { if (active) permission = { oid, reason: String(error) } },
    )
    return () => { active = false }
  })

  $effect(() => {
    if (!visible) contextMenu.close()
  })

  $effect(() => {
    if (!visible) return
    const filter = search.query ? search : null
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
      contextMenu.close()
      searchError = ''
      replacing = true
      loading = true
      const token = ++generation
      void readPage(token, 0, tip, filter, { root, preservePosition })
    })
  })

  function load() {
    if (loading || replacing || !started || next === null) return
    const filter = search.query ? search : null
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
          parent = 0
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
        if (filter) searchError = String(error)
        else report(error)
      }
    } finally {
      if (token === generation) {
        loading = replacing = false
        if (replacement) onready(replacement.root)
      }
    }
  }

  async function revert(commit: Commit) {
    const mainline = commit.parents.length > 1 ? (commit.oid === selected ? parent : 0) : null
    await run({ kind: 'revert', oid: commit.oid, parent: mainline })
  }

  function historyTarget(): HistoryTarget | null {
    const { head, branch } = snapshot
    return head && branch ? { head, branch } : null
  }

  function canEdit(commit: Commit) {
    return range.length === 1 && !busy && !snapshot.operation &&
      permission?.oid === commit.oid && !permission.reason
  }

  function validateTarget(expected: HistoryTarget) {
    if (snapshot.head === expected.head && snapshot.branch === expected.branch) return true
    report('作業ブランチの履歴が変わりました\n対象のコミットを選び直してください')
    return false
  }

  async function undo(commit: Commit) {
    const expected = historyTarget()
    if (commit.oid !== expected?.head || !canEdit(commit)) return
    const notes = []
    if (commit.parents.length > 1) notes.push('マージコミットを取り消すと、ブランチは第 1 親に戻ります')
    if ((draft.title || draft.body) && (draft.title !== commit.title || draft.body !== commit.body)) {
      notes.push('Changes のコミットメッセージの下書きが上書きされます')
    }
    if (notes.length && !await askConfirm(['直前のコミットを取り消しますか？', ...notes].join('\n'))) return
    if (validateTarget(expected)) await run({ kind: 'undo', expected })
  }

  function edit(commit: Commit, amend: boolean) {
    const expected = historyTarget()
    if (!expected || !canEdit(commit) || (amend && commit.oid !== expected.head)) return
    commitDialog.set({
      title: amend ? '直前のコミットを修正' : 'コミットメッセージを変更',
      subtitle: api.shortOid(commit.oid) + (amend
        ? ' · ステージ済みの変更を含めます'
        : ' · このコミットと、その子孫のコミット ID が変わります'),
      label: '保存',
      tone: 'change',
      initial: { title: commit.title, body: commit.body },
      submit: async draft => {
        if (!validateTarget(expected)) return false
        return amend
          ? run({ kind: 'commit', amend: true, include: [], expected, ...draft })
          : run({ kind: 'reword', oid: commit.oid, expected, ...draft })
      },
    })
  }

  function choose(index: number, extended = false) {
    if (!extended || anchor === -1) anchor = index
    if (cursor !== index) parent = 0
    cursor = index
  }

  function toggleMenu(event: MouseEvent | KeyboardEvent, index: number) {
    contextMenu.toggle(event, items[index], {
      beforeOpen: () => { if (index < lower || index > upper) choose(index) },
    })
  }

  async function rowKeys(event: KeyboardEvent, index: number) {
    if (copyShortcut(event)) {
      event.preventDefault()
      copyText(items[index].oid, 'SHA')
      return
    }
    if (isContextMenuKey(event)) {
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

  function commitActions(commit: Commit): MenuItem[] {
    const historyEdits: MenuItem[] = []
    if (snapshot.branch && range.length === 1) {
      const title = permission?.oid === commit.oid && permission.reason || undefined
      if (commit.oid === snapshot.head) {
        historyEdits.push(
          { label: '直前のコミットを取り消す', term: 'Undo', icon: 'undo', tone: 'change', title, disabled: !canEdit(commit), action: () => undo(commit) },
          { label: '直前のコミットを修正する', term: 'Amend', icon: 'amend', tone: 'change', title, disabled: !canEdit(commit), action: () => edit(commit, true) },
        )
      }
      historyEdits.push({ label: 'メッセージを変更', term: 'Reword', icon: 'edit', tone: 'change', title, disabled: !canEdit(commit), action: () => edit(commit, false) })
    }
    return [
      { ...copyMenuItem(commit.oid, 'コミットID', copyText), term: 'SHA' },
      { label: 'グラフで表示', icon: 'graph', action: () => onlocate(commit.oid) },
      ...historyEdits,
      ...(squashable ? [{ label: range.length + ' 件のコミットをまとめる', term: 'Squash', icon: 'merge', tone: 'change' as const, disabled: busy || !!snapshot.operation, action: startSquash }] : []),
      { label: '変更を打ち消すコミットを作る', term: 'Revert', icon: 'revert', tone: 'change', divider: true, disabled: busy || !!snapshot.operation, action: () => revert(commit) },
      ...(snapshot.branch && snapshot.head !== commit.oid ? [{
        label: 'ここまでの変更をまとめて打ち消す', term: 'Revert', icon: 'revert', tone: 'change' as const, disabled: busy || !!snapshot.operation,
        action: () => {
          const expected = historyTarget()
          if (expected) return run({ kind: 'revert_through', oid: commit.oid, expected })
        },
      }] : []),
      { label: 'GitHub で開く', icon: 'external', action: () => api.external('commit', commit.oid).catch(report) },
    ]
  }

  function startSquash() {
    const expected = historyTarget()
    if (!squashable || !expected) return
    const commits = range.map(commit => commit.oid)
    commitDialog.set({
      title: 'コミットをまとめる',
      subtitle: api.shortRef(expected.branch) + ' の ' + commits.length + ' 件を 1 件にまとめます',
      label: 'まとめる',
      tone: 'change',
      initial: {
        title: range[0].title,
        body: range.map(commit => commit.body).filter(Boolean).join('\n\n'),
      },
      submit: async draft => validateTarget(expected) && await run({ kind: 'squash', commits, ...draft }),
    })
  }
</script>

<div class="split history">
  <aside class="side" aria-labelledby="history-title">
    <header class="panel-title">
      <h2 id="history-title">コミット履歴</h2>
      <div class="history-search-actions">
        {#if search.query}
          <button type="button" class="search-chip" aria-label="検索を解除" title={'検索を解除 · ' + search.query}
            transition:fadeView onclick={() => { onclearsearch(); searchButton.focus({ preventScroll: true }) }}>
            検索中<Icon name="close" size={12} />
          </button>
        {/if}
        <button type="button" class="icon quiet" title="変更履歴を検索" aria-label="変更履歴を検索"
          aria-haspopup="dialog" bind:this={searchButton} onclick={onsearch}><Icon name="search" size={16} /></button>
      </div>
    </header>
    <div class="commit-list-body loading-region motion-region" bind:this={listRegion} aria-busy={loading}>
      <LoadingSpinner pending={replacing} label="コミット履歴を読み込み中" />
      <div class="commit-scroll" bind:this={list} bind:clientHeight={height} onscroll={event => {
        const element = event.currentTarget
        scroll = element.scrollTop
        contextMenu.close()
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
                aria-pressed={chosen} aria-haspopup="menu" aria-expanded={menu?.item.oid === commit.oid}
                data-index={index} title={message}
                data-copy-value={commit.oid} data-copy-label="SHA"
                onclick={event => {
                  event.currentTarget.focus({ preventScroll: true })
                  if (!event.shiftKey && (cursor === index || menu?.anchor === event.currentTarget)) toggleMenu(event, index)
                  else choose(index, event.shiftKey)
                }} oncontextmenu={event => toggleMenu(event, index)}
                onkeydown={event => rowKeys(event, index)} oncopy={event => copyText(commit.oid, 'SHA', event)}>
                <Avatar name={commit.author} online={communication && visible} />
                <span class="commit-description">
                  <span class="truncate">{message}</span>
                  <small class="truncate" title={commit.date}>{commit.author.replace(/ <[^<>]*>$/, '')} · {relativeTime(commit.date)}</small>
                </span>
                {#if visible && aiOids.has(commit.oid)}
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
  </aside>
  <CommitInspector {visible} oid={range.length > 1 ? null : selected} {historyRange} selectionCount={range.length}
    bind:parent splitFiles waiting={replacing && !items.length} {copyText} {report} {onsearchpath} />
</div>

{#if menu}
  {#key menu}<MenuPanel items={commitActions(menu.item)} title={range.length > 1 ? range.length + ' 件のコミット' : menu.item.title}
    anchor={menu.anchor} anchorEdge="right" close={contextMenu.close} />{/key}
{/if}

<style>
  .history { grid-template-columns: clamp(225px, 27%, 360px) minmax(0, 1fr); }
  .commit-list-body { flex: 1; display: flex; }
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
  .history-search-actions { display: flex; align-items: center; gap: 4px; }
  .search-chip { min-height: 23px; padding: 2px 6px; border-radius: 12px; font-size: 11px;
    white-space: nowrap; color: var(--accent-hover); background: var(--selection-strong); }
  .search-chip:hover:not(:disabled) { background: hsl(var(--hue-blue) 65% 27%); }
  .list-bottom { margin: 10px; }
</style>
