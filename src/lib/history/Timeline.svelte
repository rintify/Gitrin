<script lang="ts">
  import * as api from '../api'
  import { regenerateMessage } from '../ai/api'
  import type { Action, Commit, Draft, HistoryTarget, Search, Snapshot } from '../api'
  import { copyMenuItem, type CopyText } from '../clipboard'
  import { askConfirm, commitDialog } from '../ui/dialog'
  import CommitList from './CommitList.svelte'
  import CommitInspector from '../commits/CommitInspector.svelte'
  import Icon from '../ui/Icon.svelte'
  import { fadeView } from '../ui/motion'
  import { remoteTipKey } from '../repositoryRefs'
  import { createContextMenu } from '../ui/contextMenu.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'

  let { visible, pushing, communication, search, historyStartRequest, aiOids, onsearch, onsearchpath, onclearsearch, snapshot, draft, busy, run, report, copyText, onlocate, onready }: {
    visible: boolean; pushing: boolean; communication: boolean; search: Search; historyStartRequest: number
    aiOids: Set<string>
    onsearch: (event: MouseEvent & { currentTarget: HTMLButtonElement }) => void
    onsearchpath: (path: string) => void; onclearsearch: () => void
    snapshot: Snapshot; draft: Draft; busy: boolean; run: (action: Action) => Promise<boolean>
    report: (error: unknown) => void; copyText: CopyText; onlocate: (oid: string) => void; onready: (root: string) => void
  } = $props()
  let searchButton: HTMLButtonElement
  let range = $state.raw<Commit[]>([])
  let waiting = $state(false)
  let permission = $state<{ oid: string; reason: string } | null>(null)
  let parent = $state(0)
  let selected = $state<string | null>(null)
  const remoteTips = $derived(remoteTipKey(snapshot.branches))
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
    const root = snapshot.root
    commitDialog.set({
      title: amend ? '直前のコミットを修正' : 'コミットメッセージを変更',
      subtitle: api.shortOid(commit.oid) + (amend
        ? ' · ステージ済みの変更を含めます'
        : ' · このコミットと、その子孫のコミット ID が変わります'),
      label: '保存',
      tone: 'change',
      initial: { title: commit.title, body: commit.body },
      regenerate: amend ? undefined : signal => regenerateMessage(root, expected.branch, commit.oid, signal),
      submit: async draft => {
        if (!validateTarget(expected)) return false
        return amend
          ? run({ kind: 'commit', amend: true, include: [], expected, ...draft })
          : run({ kind: 'reword', oid: commit.oid, expected, ...draft })
      },
    })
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
    <CommitList {visible} tip={snapshot.head} {snapshot} {communication} {copyText} {report} {search} {historyStartRequest}
      {pushing} {aiOids} {onready} {menu} bind:waiting onselection={selectionChanged} closeMenu={contextMenu.close}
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
