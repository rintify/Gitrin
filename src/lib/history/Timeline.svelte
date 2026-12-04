<script lang="ts">
  import * as api from '../api'
  import type { Action, Commit, Draft, Search, Snapshot } from '../api'
  import { copyMenuItem, type CopyText } from '../clipboard'
  import { commitDialog } from '../ui/dialog'
  import CommitList, { type PulledHistory } from './CommitList.svelte'
  import CommitInspector from '../commits/CommitInspector.svelte'
  import Icon from '../ui/Icon.svelte'
  import { fadeView } from '../ui/motion'
  import { createHistoryEdits } from './historyEdits.svelte'
  import { createContextMenu } from '../ui/contextMenu.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'
  import { reasonOf, reasons } from '../ui/unavailable'

  let { visible, pushing, pulledHistory, communication, search, aiOids, onsearch, onsearchpath, onclearsearch, snapshot, draft, busy, run, report, copyText, onlocate, onready }: {
    visible: boolean; pushing: boolean; communication: boolean; search: Search
    pulledHistory?: PulledHistory
    aiOids: Set<string>
    onsearch: (event: MouseEvent & { currentTarget: HTMLButtonElement }) => void
    onsearchpath: (path: string) => void; onclearsearch: () => void
    snapshot: Snapshot; draft: Draft; busy: boolean; run: (action: Action) => Promise<boolean>
    report: (error: unknown) => void; copyText: CopyText; onlocate: (oid: string) => void; onready: (root: string) => void
  } = $props()
  let searchButton: HTMLButtonElement
  let range = $state.raw<Commit[]>([])
  let waiting = $state(false)
  let parent = $state(0)
  let selected = $state<string | null>(null)
  const historyEdits = createHistoryEdits(() => ({ snapshot, draft, busy }), () => visible ? selected : null,
    action => run(action), error => report(error))
  const contextMenu = createContextMenu<Commit>()
  const menu = $derived(contextMenu.current)
  function selectionChanged(next: Commit[], cursorOid: string | null) {
    if (cursorOid !== selected) parent = 0
    selected = cursorOid
    range = next
  }
  const historyRange = $derived(range.length >= 2
    ? { oldest: range[range.length - 1].oid, newest: range[0].oid } : null)
  const squashable = $derived(Boolean(snapshot.branch && snapshot.head && historyRange &&
    range.every((commit, index) => commit.parents.length <= 1 &&
      (index === 0 || range[index - 1].parents[0] === commit.oid))))

  async function revert(commit: Commit) {
    const mainline = commit.parents.length > 1 ? (commit.oid === selected ? parent : 0) : null
    await run({ kind: 'revert', oid: commit.oid, parent: mainline })
  }

  function canEdit(commit: Commit) {
    return range.length === 1 && historyEdits.canEdit(commit.oid)
  }

  function edit(commit: Commit, amend: boolean) {
    const context = historyEdits.target()
    if (!context || !canEdit(commit) || (amend && commit.oid !== context.expected.head)) return
    const { root, expected } = context
    commitDialog.set({
      title: amend ? '直前のコミットを修正' : 'コミットメッセージを変更',
      subtitle: api.shortOid(commit.oid) + (amend
        ? ' · ステージ済みの変更を含めます'
        : ' · このコミットと、その子孫のコミット ID が変わります'),
      label: '保存',
      tone: 'change',
      initial: { title: commit.title, body: commit.body },
      regenerationTarget: amend ? undefined : { root, branch: expected.branch, oid: commit.oid },
      submit: async draft => {
        if (!historyEdits.validate(context)) return false
        return amend
          ? run({ kind: 'commit', amend: true, include: [], expected, ...draft })
          : run({ kind: 'reword', oid: commit.oid, expected, ...draft })
      },
    })
  }

  function commitActions(commit: Commit): MenuItem[] {
    const editItems: MenuItem[] = []
    if (snapshot.branch && range.length === 1) {
      const blocked = historyEdits.editBlocked(commit.oid)
      if (commit.oid === snapshot.head) {
        editItems.push(
          historyEdits.undoItem(commit.oid, () => commit),
          { label: '直前のコミットを修正する', term: 'Amend', icon: 'amend', tone: 'change', disabled: blocked, action: () => edit(commit, true) },
        )
      }
      editItems.push({ label: 'メッセージを変更', term: 'Reword', icon: 'edit', tone: 'change', disabled: blocked, action: () => edit(commit, false) })
    }
    return [
      { ...copyMenuItem(commit.oid, 'コミットID', copyText), term: 'SHA' },
      { label: 'グラフで表示', icon: 'graph', action: () => onlocate(commit.oid) },
      ...editItems,
      ...(squashable ? [{ label: range.length + ' 件のコミットをまとめる', term: 'Squash', icon: 'merge', tone: 'change' as const, disabled: reasonOf(busy && reasons.busy, !!snapshot.operation && reasons.operation(snapshot.operation)), action: startSquash }] : []),
      { label: '変更を打ち消すコミットを作る', term: 'Revert', icon: 'revert', tone: 'change', divider: true, disabled: reasonOf(busy && reasons.busy, !!snapshot.operation && reasons.operation(snapshot.operation)), action: () => revert(commit) },
      ...(snapshot.branch && snapshot.head !== commit.oid ? [{
        label: 'ここまでの変更をまとめて打ち消す', term: 'Revert', icon: 'revert', tone: 'change' as const, disabled: reasonOf(busy && reasons.busy, !!snapshot.operation && reasons.operation(snapshot.operation)),
        action: () => {
          const context = historyEdits.target()
          if (context) return run({ kind: 'revert_through', oid: commit.oid, expected: context.expected })
        },
      }] : []),
      { label: 'GitHub で開く', icon: 'external', action: () => api.external('commit', commit.oid).catch(report) },
    ]
  }

  function startSquash() {
    const context = historyEdits.target()
    if (squashable && context) historyEdits.squash(context, range.map(commit => commit.oid), range)
  }
</script>

<div class="split history">
  <aside class="side" aria-labelledby="history-title">
    <header class="panel-title">
      <h2 id="history-title">コミット履歴</h2>
      <div class="history-search-actions">
        {#if search.query}
          <button type="button" class="search-chip" aria-label="検索を解除" data-tooltip={'検索を解除 · ' + search.query}
            transition:fadeView onclick={() => { onclearsearch(); searchButton.focus({ preventScroll: true }) }}>
            検索中<Icon name="close" size={12} />
          </button>
        {/if}
        <button type="button" class="icon quiet" data-tooltip="変更履歴を検索" aria-label="変更履歴を検索"
          aria-haspopup="dialog" bind:this={searchButton} onclick={onsearch}><Icon name="search" size={16} /></button>
      </div>
    </header>
    <CommitList {visible} tip={snapshot.head} {snapshot} {communication} {copyText} {report} {search} followTip
      {pushing} {pulledHistory} {aiOids} {onready} {menu} bind:waiting onselection={selectionChanged} closeMenu={contextMenu.close}
      onmenu={(event, commit, beforeOpen) => contextMenu.toggle(event, commit, { beforeOpen })} />
  </aside>
  <CommitInspector {visible} oid={range.length > 1 ? null : selected} {historyRange} selectionCount={range.length}
    bind:parent {waiting} {copyText} {report} {onsearchpath} />
</div>

{#if menu}
  {#key menu}<MenuPanel items={commitActions(menu.item)} title={range.length > 1 ? range.length + ' 件のコミット' : menu.item.title}
    anchor={menu.anchor} anchorEdge="right" close={contextMenu.close} />{/key}
{/if}

<style>
  .history { grid-template-columns: clamp(225px, 27%, 360px) minmax(0, 1fr); }
  .history-search-actions { display: flex; align-items: center; gap: 4px; }
  .search-chip { min-height: 23px; padding: 2px 6px; border-radius: 12px; font-size: 11px;
    white-space: nowrap; color: var(--accent-hover); background: var(--selection-strong); }
  .search-chip:hover:not(:disabled) { background: hsl(var(--hue-blue) 65% 27%); }
</style>
