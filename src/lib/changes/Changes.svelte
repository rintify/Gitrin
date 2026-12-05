<script lang="ts">
  import EnterShortcut from '../ui/EnterShortcut.svelte'
  import { untrack } from 'svelte'
  import { SvelteMap, SvelteSet } from 'svelte/reactivity'
  import * as api from '../api'
  import type { Action, Change, ConflictFileAction, Draft, Snapshot } from '../api'
  import { askConfirm, commitDialog } from '../ui/dialog'
  import { copyFilePath, type CopyText } from '../clipboard'
  import { createContextMenu, isContextMenuKey } from '../ui/contextMenu.svelte'
  import { createViewCrossfade, slideView } from '../ui/motion'
  import { parseDiff } from '../diff/diff'
  import ConflictActions from './ConflictActions.svelte'
  import SubmoduleDiff from '../submodules/SubmoduleDiff.svelte'
  import type { Submodule } from '../submodules/api'
  import { changeInDirectory } from './changeScope'
  import CheckButton from '../ui/CheckButton.svelte'
  import DiffView from '../diff/DiffView.svelte'
  import DiffViewButtons from '../diff/DiffViewButtons.svelte'
  import { mediaPreview } from '../diff/media'
  import { withoutLines, transferPlan, refreshLinePlan, type LineSelection, type LinePlan, type StageState } from './linePlan'
  import type { ConflictControl, DiffSection } from '../diff/diffModel'
  import FileStatus from '../files/FileStatus.svelte'
  import FileTree from '../files/FileTree.svelte'
  import { filePathActions } from '../files/fileActions'
  import { executeShortcut } from '../ui/shortcuts'
  import Dropdown from '../ui/Dropdown.svelte'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'
  import { pendingUnavailable, reasonOf, reasons, unavailable, type Reason } from '../ui/unavailable'

  let { snapshot, revision, visible, draft = $bindable(), busy, staging: gitStaging, run, report, copyText, conflictRequest, continueOperation, continueLabel, editedResolutions, checkoutSelections, addSubmodule, inspectSubmodule, openSubmodule, useSubmoduleCheckout }: {
    snapshot: Snapshot; revision: number; visible: boolean; draft: Draft; busy: boolean; staging: boolean; conflictRequest: number
    run: (action: Action) => Promise<boolean>; report: (error: unknown) => void; copyText: CopyText
    continueOperation: () => void; continueLabel: string; editedResolutions: Set<string>
    checkoutSelections: SvelteMap<string, LinePlan | null>
    addSubmodule: () => void; inspectSubmodule: (path: string) => void
    openSubmodule: (root: string, oid?: string) => Promise<boolean>
    useSubmoduleCheckout: (module: Submodule) => Promise<void>
  } = $props()
  let path = $state('')
  let record = $state('')
  let sections = $state.raw<DiffSection[]>([])
  let previewPatch = $state<string>()
  let conflict = $state.raw<api.ConflictView | null>(null)
  const editing = new SvelteSet<number>()
  const conflictInput = $derived(conflict?.segments.some(segment => segment.kind === 'block')
    ? { segments: conflict.segments, editing: [...editing] } : undefined)
  const branch = $derived(api.shortRef(snapshot.branch) || (snapshot.head ?? '').slice(0, 8))
  let detail = $state('')
  let diffPending = $state(false)
  let presented = $state.raw<{ key: string; file: Change; resolvedOnly: boolean }>()
  let handledConflictRequest = 0
  let fileList = $state<HTMLDivElement>()
  let fileTree = $state<ReturnType<typeof FileTree>>()
  type MenuTarget = { kind: 'file'; file: Change } | { kind: 'directory'; path: string }
  const treeMenu = createContextMenu<MenuTarget>()
  const menu = $derived(treeMenu.current)
  const crossfade = createViewCrossfade()
  let detailRegion = $state<HTMLDivElement>()
  let detailContent = $state<HTMLDivElement>()
  const filesStaged = $derived(snapshot.changes.filter(file => file.staged !== '.' && !file.conflict))
  const filesUnstaged = $derived(snapshot.changes.filter(file => file.unstaged !== '.' || file.conflict))
  // Missing means use the file default. Null means explicitly excluded.
  const overrides = $derived(checkoutSelections)
  let syncingPlans = $state(false)
  let planSyncError = $state('')
  let adjustingLines = $state(false)
  let stalePlanPath = $state('')
  const staging = $derived(gitStaging || adjustingLines || syncingPlans)
  const changedPaths = $derived(new Set(snapshot.changes.map(file => file.path)))
  const conflicts = $derived(snapshot.changes.filter(file => file.conflict).length)
  const operationActive = $derived(!!snapshot.operation || conflicts > 0)
  const plannedPaths = $derived.by(() => {
    const planned = new Set<string>()
    if (operationActive) return planned
    for (const file of filesUnstaged) {
      if (!file.submodule && !overrides.has(file.path)) planned.add(file.path)
    }
    return planned
  })
  const partialPlans = $derived(operationActive ? [] : filesUnstaged.flatMap(file => {
    const plan = overrides.get(file.path)
    return plan?.lines.length ? [{ path: file.path, ...plan }] : []
  }))
  const commitCount = $derived(new Set([...filesStaged.map(file => file.path), ...plannedPaths, ...partialPlans.map(plan => plan.path)]).size)
  const plannedPath = $derived(presented?.file.path ?? path)
  const displayedPlan = $derived(overrides.get(plannedPath))
  const plannedLines: LineSelection = $derived(plannedPaths.has(plannedPath) ? 'all'
    : !operationActive && displayedPlan && sections.some(s => !s.staged && s.patch === displayedPlan.patch) ? displayedPlan.lines : [])
  const resolvedConflicts = $derived(new Set(snapshot.resolvedConflicts))
  const files = $derived.by(() => {
    const entries = snapshot.changes.map(file => ({ file, resolvedOnly: false }))
    for (const path of resolvedConflicts) {
      if (!changedPaths.has(path)) entries.push({
        file: { path, oldPath: null, staged: '.', unstaged: '.', conflict: false, conflictStages: 0, submodule: false },
        resolvedOnly: true,
      })
    }
    const seen = new Set<string>()
    return entries.sort((a, b) => a.file.path.localeCompare(b.file.path)).map(entry => {
      const { file } = entry
      const key = seen.has(file.path) ? file.path + '\0' : file.path
      seen.add(file.path)
      return { ...entry, key }
    })
  })
  const selected = $derived(files.find(entry => entry.key === record) ?? files.find(entry => entry.file.path === path))
  const displayed = $derived(selected?.file)
  const changeVersion = $derived(snapshot.changeVersion)
  const head = $derived(snapshot.head)
  const resolvedOnlySelected = $derived(selected?.resolvedOnly ?? false)
  const loading = $derived(!!selected && selected.key !== presented?.key)
  export function operationPlan(): api.OperationPlan {
    const partial = partialPlans.filter(plan => {
      const selected = new Set(plan.lines)
      return parseDiff(plan.patch).every(line => (line.kind !== 'add' && line.kind !== 'remove') || selected.has(line.index))
    })
    return { version: snapshot.changeVersion, root: snapshot.root, head: snapshot.head, branch: snapshot.branch, changes: snapshot.changes,
      include: [...plannedPaths], partial, ready: !staging && !planSyncError, save_branch: null }
  }

  export async function animateCommittedFiles(next: Snapshot) {
    if (visible && fileTree) {
      await fileTree.swipeRemovedFiles(new Set([...next.changes.map(file => file.path), ...next.resolvedConflicts]))
    }
  }

  export function focusPath(name: string) {
    const entry = files.find(entry => entry.file.path === name)
    if (entry) select(entry.file, entry.key)
  }

  $effect(() => {
    const paths = changedPaths
    untrack(() => {
      for (const path of overrides.keys()) {
        if (!paths.has(path)) overrides.delete(path)
      }
    })
  })

  // Reconcile all changed files, including those whose diff was never opened.
  $effect(() => {
    const changes = snapshot.changes
    revision
    if (gitStaging || busy || adjustingLines || operationActive) return
    let active = true
    untrack(() => {
      const pending = overrides.size ? changes.filter(file => file.unstaged !== '.' && overrides.get(file.path) != null) : []
      if (overrides.size) {
        const unstaged = new Set(filesUnstaged.map(file => file.path))
        for (const path of overrides.keys()) if (!unstaged.has(path)) overrides.delete(path)
      }
      syncingPlans = pending.length > 0
      planSyncError = ''
      // Read sequentially so a bulk save does not start one Git process per file.
      async function reconcile() {
        for (const file of pending) {
          if (!active) return
          const previous = overrides.get(file.path)
          if (!previous) continue
          let patch: string
          try {
            patch = await workingPatch(file, false)
          } catch (error) {
            if (!previous.lines.length && String(error).includes('UTF-8 以外の差分')) continue
            throw new Error(file.path + '\n' + String(error))
          }
          if (!active) return
          const next = refreshLinePlan(previous, patch)
          if (!next && previous.lines.length) stalePlanPath = file.path
          if (next !== previous && overrides.get(file.path) === previous) overrides.set(file.path, next ?? { patch, lines: [] })
        }
      }
      void reconcile().catch(error => {
        if (active) planSyncError = 'ステージ予定の確認に失敗しました\n' + String(error)
      }).finally(() => { if (active) syncingPlans = false })
    })
    return () => { active = false; syncingPlans = false }
  })

  $effect(() => {
    if (!displayed) {
      const first = files[0]
      if (first) select(first.file, first.key)
    }
  })

  $effect(() => {
    if (!visible || conflictRequest === handledConflictRequest) return
    if (focusFirstConflict()) handledConflictRequest = conflictRequest
  })

  function focusFirstConflict(smooth = false) {
    const first = files.find(entry => entry.file.conflict)
    if (!first) return false
    select(first.file, first.key)
    void fileTree?.focusFile(first.key, '.file-name[aria-pressed="true"]', smooth)
    return true
  }

  $effect(() => {
    if (!visible) { treeMenu.close(); return }
    changeVersion
    head
    record
    path
    const resolvedOnly = resolvedOnlySelected
    const entry = untrack(() => selected)
    // Conflicts only need another read when the repository state or selection changes.
    if (entry && !entry.file.conflict && !resolvedOnly) revision
    let active = true
    diffPending = Boolean(entry)
    if (!entry) {
      presented = undefined
      conflict = null
      sections = []
      previewPatch = undefined
      detail = ''
      return
    }

    const present = (next: DiffSection[], view: api.ConflictView | null, patch?: string, error = '') => {
      if (!active) return
      const changedFile = presented?.key !== entry.key
      function show() {
        if (changedFile) editing.clear()
        if (changedFile || sections.length !== next.length || next.some((section, i) => {
          const previous = sections[i]
          return section.patch !== previous.patch || section.staged !== previous.staged ||
            section.editable !== previous.editable || section.error !== previous.error
        })) sections = next
        if (changedFile || conflict?.version !== view?.version) conflict = view
        previewPatch = patch
        detail = error
        presented = entry
      }
      if (changedFile || Boolean(detail) !== Boolean(error) || presented?.file.conflict !== entry.file.conflict) {
        crossfade(detailRegion, detailContent, show)
      } else show()
    }

    const { file: source } = entry
    const pending = (async () => {
      let view: api.ConflictView | null = null
      const canHaveBlocks = (source.conflictStages & 6) === 6
      if (source.conflict && canHaveBlocks && !source.submodule) {
        view = await api.conflictView(source.path).catch(() => null)
        if (!active) return
        if (view?.segments.some(segment => segment.kind === 'block')) {
          present([], view)
          return
        }
      }
      if (source.conflict) {
        present([], view, await api.conflictPatch(source.path))
        return
      }
      present(await loadDiffSections(source), null)
    })()
    pending.catch(error => present([], null, undefined, String(error)))
      .finally(() => { if (active) diffPending = false })
    return () => { active = false }
  })

  function workingPatch(file: Change, staged: boolean) {
    const kind = staged ? file.staged : file.unstaged
    const oldPath = kind === 'R' || kind === 'C' ? file.oldPath : null
    return api.diff({ kind: 'working', staged }, { path: file.path, oldPath, kind })
  }

  function loadDiffSections(file: Change): Promise<DiffSection[]> {
    return Promise.all([true, false].filter(staged => (staged ? file.staged : file.unstaged) !== '.').map(async staged => {
      const kind = staged ? file.staged : file.unstaged
      const editable = !file.submodule && !(file.oldPath && (staged || kind === 'R'))
      try {
        const patch = await workingPatch(file, staged)
        return { staged, patch, editable }
      } catch (error) {
        return { staged, patch: '', editable: false, error: String(error) }
      }
    }))
  }

  function loadContext(file: Change) {
    const renamed = file.unstaged === 'R' || file.unstaged === 'C'
    return api.diffContext(null, (renamed && file.oldPath) || file.path, file.unstaged === '?' || file.staged === 'D')
  }

  function loadPresentedContext() {
    return presented ? loadContext(presented.file) : Promise.resolve(null)
  }

  function select(file: Change, key: string) {
    path = file.path
    record = key
  }

  async function chooseConflict(block: number, side: api.ConflictSide) {
    if (!conflict || loading || diffPending) return
    const file = record
    if (await run({ kind: 'choose_conflict', path, version: conflict.version, block, side }) && file === record) editing.delete(block)
  }

  function editConflict(block: number, open: boolean) {
    if (open) editing.add(block)
    else editing.delete(block)
  }
  function updateCommitSelection(files: Change[], unstage: boolean) {
    for (const file of files) {
      if (stalePlanPath === file.path) stalePlanPath = ''
      if (unstage) {
        if (changedPaths.has(file.path)) overrides.set(file.path, null)
        if (file.staged === 'R' && file.oldPath && changedPaths.has(file.oldPath)) overrides.set(file.oldPath, null)
      } else {
        overrides.delete(file.path)
      }
    }
  }
  async function stageAll(files: Change[], unstage: boolean, directory?: string) {
    const paths = files.map(file => file.path)
    if (paths.length && await run({ kind: 'stage_files', staged: unstage, paths, directory })) updateCommitSelection(files, unstage)
  }
  function acceptAllConflicts(incoming: boolean, directory?: string) {
    return run({ kind: 'accept_all_conflicts', head: snapshot.head, expected_changes: snapshot.changeVersion, incoming, directory })
  }
  function toggleFile(file: Change) {
    if (plannedPaths.has(file.path) || (file.staged === '.' && overrides.get(file.path)?.lines.length)) overrides.set(file.path, null)
    else void stage(file, file.staged !== '.' && file.unstaged === '.')
  }
  async function resetTracking(directory?: string) {
    const { root } = snapshot
    const title = directory ? directory + '\nこのディレクトリの追跡対象をリセットしますか？'
      : '現在の無視ルールを使って、追跡対象をリセットしますか？'
    if (await askConfirm(title + '\n現在の無視ルールを適用し、ステージの内容を作業ツリーの状態で置き換えます\n作業ファイルはそのままです') && snapshot.root === root) {
      await run({ kind: 'reset_tracking', root, directory })
    }
  }
  async function ignorePath(path: string) {
    const { root } = snapshot
    if (await askConfirm(path + '\n追跡から除外しますか？\n.gitignore に追加し、追跡中なら Git の管理から外します\n作業ファイルはそのままです') &&
      snapshot.root === root) await run({ kind: 'ignore_path', root, path })
  }
  function ignoreItem(path: string, blocked: Reason): MenuItem {
    return { label: '追跡から除外', icon: 'minus', tone: 'remove', divider: true,
      disabled: reasonOf(blocked, busy && reasons.busy, staging && reasons.staging, operationActive && reasons.operation(snapshot.operation)),
      action: () => ignorePath(path) }
  }
  function discard(scope: { path?: string; directory?: string } = {}) {
    return run({
      kind: 'discard_all', head: snapshot.head, branch: snapshot.branch,
      expected_changes: snapshot.changeVersion, ...scope,
    })
  }
  function commitNewBranchItem(): MenuItem {
    return { label: '新規ブランチにコミット', icon: 'branch', divider: true,
      disabled: reasonOf(primaryReason, staging && reasons.staging, operationActive && reasons.operation(snapshot.operation)),
      action: () => openCommit(true) }
  }
  function bulkActions(directory?: string): MenuItem[] {
    const locked = reasonOf(busy && reasons.busy, staging && reasons.staging)
    const changes = directory ? snapshot.changes.filter(file => changeInDirectory(file, directory, false)) : snapshot.changes
    const hasConflicts = directory ? changes.some(file => file.conflict) : conflicts > 0
    const items: MenuItem[] = directory ? filePathActions(directory, report, copyText, false) : []
    if (hasConflicts) {
      items.push(
        { label: 'すべて取り込む', divider: !!directory, icon: 'pull', tone: 'change', disabled: locked, action: () => acceptAllConflicts(true, directory) },
        { label: 'すべて取り込まない', icon: 'minus', tone: 'change', disabled: locked, action: () => acceptAllConflicts(false, directory) },
      )
    } else {
      const toStage = directory ? changes.filter(file => file.unstaged !== '.' &&
        changeInDirectory(file, directory, file.unstaged === 'R')) : filesUnstaged
      const toUnstage = directory ? changes.filter(file => file.staged !== '.' && changeInDirectory(file, directory, true)) : filesStaged
      items.push(
        { label: 'すべて Stage', divider: !!directory, icon: 'plus', tone: 'add', disabled: locked || !toStage.length && 'Stage する変更はありません', action: () => stageAll(toStage, false, directory) },
        { label: 'すべて Unstage', icon: 'minus', tone: 'remove', disabled: locked || !toUnstage.length && 'Unstage する変更はありません', action: () => stageAll(toUnstage, true, directory) },
      )
    }
    if (!directory) items.push(commitNewBranchItem(), {
      label: 'サブモジュールを追加', icon: 'plus', tone: 'add',
      disabled: locked || operationActive && reasons.operation(snapshot.operation), action: addSubmodule,
    })
    if (directory) items.push({
      label: '変更を破棄', icon: 'trash', tone: 'remove', divider: true,
      disabled: locked || !changes.length && '破棄する変更はありません',
      action: () => discard({ directory }),
    })
    if (directory) items.push(ignoreItem(directory, changes.some(file => file.submodule) && 'サブモジュールは追跡から除外できません'))
    items.push({
      label: '追跡対象をリセット', icon: 'amend', divider: true, tone: 'change',
      disabled: locked || operationActive && reasons.operation(snapshot.operation), action: () => resetTracking(directory),
    })
    return items
  }
  function toggleTreeMenu(event: MouseEvent | KeyboardEvent, target: MenuTarget) {
    treeMenu.toggle(event, target, { atPointer: false })
  }
  function changeConflict(file: Change, action: ConflictFileAction) {
    return run({ kind: 'conflict_file', file, head: snapshot.head, action, expected_changes: snapshot.changeVersion })
  }
  async function reopenConflict(file: Change) {
    const { root, head } = snapshot
    if (await askConfirm(file.path + '\n競合を未解決に戻しますか？\n元の競合情報をインデックスに復元し、作業ファイルは保持します') &&
      snapshot.root === root) await run({ kind: 'reopen_conflict', path: file.path, head })
  }
  function fileActions(file: Change): MenuItem[] {
    const locked = reasonOf(busy && reasons.busy, staging && reasons.staging)
    const unchanged = file.staged === '.' && file.unstaged === '.'
    const items = filePathActions(file.path, report, copyText)
    if (file.conflict) {
      items.push(
        { label: '取り込まない', icon: 'minus', tone: 'change', divider: true, disabled: locked,
          title: 'このファイルの未解決の競合に現在側を採用', action: () => changeConflict(file, 'accept_current') },
        { label: '取り込む', icon: 'pull', tone: 'change', disabled: locked,
          title: 'このファイルの未解決の競合に取り込み側を採用', action: () => changeConflict(file, 'accept_incoming') },
      )
    } else if (!unchanged) {
      items.push(
        { label: 'ファイル全体を Stage', icon: 'plus', tone: 'add', divider: true, disabled: locked || file.unstaged === '.' && 'Stage する変更はありません', action: () => stage(file, false) },
        { label: 'ファイル全体を Unstage', icon: 'minus', tone: 'remove', disabled: locked || file.staged === '.' && 'Unstage する変更はありません', action: () => stage(file, true) },
      )
    }
    items.push(commitNewBranchItem())
    if (resolvedConflicts.has(file.path)) items.push({
      label: '競合を未解決に戻す', icon: 'undo', tone: 'change', divider: true, disabled: locked, action: () => reopenConflict(file),
    })
    items.push(ignoreItem(file.path, file.submodule && 'サブモジュールは追跡から除外できません'))
    if (!unchanged) items.push({
      label: '変更を破棄', icon: 'trash', tone: 'remove', divider: true,
      disabled: locked, action: () => discard({ path: file.path }),
    })
    return items
  }
  async function stage(file: Change, unstage: boolean) {
    if (await run({ kind: 'stage', path: file.path, staged: unstage, patch: null, lines: [] })) updateCommitSelection([file], unstage)
  }
  async function toggleLines(file: Change, section: DiffSection, indexes: number[], state: StageState) {
    if (busy || staging || diffPending) return
    if (state === 'planned') {
      stalePlanPath = ''
      const next = withoutLines(section.patch, plannedLines, indexes)
      overrides.set(file.path, next)
      return
    }
    const previous = overrides.get(file.path) ?? (plannedPaths.has(file.path)
      ? withoutLines(sections.find(s => !s.staged)?.patch ?? '', 'all', []) : undefined)
    const before = sections
    adjustingLines = true
    try {
      if (!await run({ kind: 'stage', path: file.path, staged: section.staged, patch: section.patch, lines: indexes })) return
      stalePlanPath = ''
      overrides.set(file.path, null)
      const current = snapshot.changes.find(change => change.path === file.path && change.unstaged !== '.')
      if (!current && snapshot.changes.some(change => change.path === file.path && change.staged !== '.')) {
        overrides.delete(file.path)
      }
      if (current && !operationActive) {
        const after = await loadDiffSections(current)
        const patch = after.find(section => !section.staged && !section.error)?.patch
        if (patch !== undefined) {
          const next = previous && transferPlan(previous, before, after)
          overrides.set(file.path, next || { patch, lines: [] })
          if (previous && !next) stalePlanPath = file.path
        }
      }
    } finally {
      adjustingLines = false
    }
  }
  const primaryReason = $derived(reasonOf(busy && reasons.busy, conflicts > 0 && reasons.conflicts, snapshot.operation
    ? staging && reasons.staging
    : reasonOf(planSyncError && 'ステージ予定の確認に失敗しました', !commitCount && 'コミットする変更がありません')))

  export function executePrimary() {
    if (primaryReason || staging) return
    treeMenu.close()
    if (snapshot.operation) continueOperation()
    else openCommit()
  }

  function openCommit(newBranch = false) {
    const { root, head, branch, changeVersion } = snapshot
    const include = [...plannedPaths]
    const planned_lines = partialPlans
    const remaining = filesUnstaged.filter(file => !plannedPaths.has(file.path))
    const plannedCount = include.length + planned_lines.length
    const summary = 'ステージ済み ' + filesStaged.length + ' 件' + (plannedCount ? ' · ステージ予定 ' + plannedCount + ' 件' : '')
    commitDialog.set({
      title: newBranch ? '新規ブランチにコミット' : 'コミットを作成',
      newBranch,
      allowEmptyTitle: true,
      subtitle: summary + (snapshot.branch ? ' · ' + api.shortRef(snapshot.branch) : ''),
      label: 'Commit',
      executeWithShortcut: true,
      tone: 'add',
      initial: { ...draft },
      cancel: message => { draft = message },
      submit: async (message, name) => {
        if (snapshot.root !== root || snapshot.head !== head || snapshot.branch !== branch || operationActive) {
          report('コミット先が変わりました\nChanges で対象を確認し直してください')
          return false
        }
        const changedPlan = planned_lines.length !== partialPlans.length || planned_lines.some((plan, i) => {
          const current = partialPlans[i]
          return plan.path !== current.path || plan.patch !== current.patch || plan.lines !== current.lines
        })
        if (staging || planSyncError || changedPlan || include.length !== plannedPaths.size || include.some(path => !plannedPaths.has(path))) {
          draft = message
          commitDialog.set(null)
          report('ステージ予定が更新されました\nChanges で対象を確認してからコミットしてください')
          return false
        }
        const selection = { ...message, include, planned_lines }
        const saved = await run(newBranch
          ? { kind: 'commit_new_branch', ...selection, name: name ?? '', head, branch, version: changeVersion }
          : { kind: 'commit', ...selection, amend: false })
        if (saved) {
          draft = { title: '', body: '' }
          const unstaged = new Map(snapshot.changes.filter(change => change.unstaged !== '.').map(change => [change.path, change]))
          for (const file of remaining) {
            const current = unstaged.get(file.path)
            if (!current || overrides.get(file.path) === null) continue
            overrides.set(file.path, null)
            try {
              const patch = await workingPatch(current, false)
              overrides.set(file.path, { patch, lines: [] })
            } catch {
              // Keep the remaining changes excluded if their baseline cannot be read.
            }
          }
        }
        return saved
      },
    })
  }
  let diffView = $state<ReturnType<typeof DiffView>>()
</script>

<div class="split changes">
  <aside class="side">
    <header class="panel-title changes-title">
      <h2>変更ファイル</h2>
      <div class="changes-actions">
        <button class="icon quiet tone-remove" type="button" aria-label="変更を破棄" data-tooltip="変更を破棄"
          {...unavailable(busy && reasons.busy, gitStaging && reasons.staging, !snapshot.changes.length && !snapshot.operation && '破棄する変更はありません')}
          onclick={() => discard()}><Icon name="trash" size={16} /></button>
        <Dropdown compact icon="more" title="変更ファイルの一括操作" label="変更ファイルの一括操作" disabled={busy && reasons.busy} items={bulkActions()} />
      </div>
    </header>
    <div class="file-list" bind:this={fileList} onscroll={() => treeMenu.close()}>
      <FileTree bind:this={fileTree} scroller={fileList} {files} pathFor={entry => entry.file.path} keyFor={entry => entry.key}
        ondirectorymenu={(event, path) => toggleTreeMenu(event, { kind: 'directory', path })}>
        {#snippet row({ file, key, resolvedOnly }, label)}
          {@const status = file.conflict ? '!' : resolvedOnly ? 'resolved'
              : Object.hasOwn(snapshot.headChanges, file.path) ? snapshot.headChanges[file.path]
              : file.staged === 'D' || file.unstaged === 'D' ? 'D'
              : file.staged !== '.' ? file.staged : file.unstaged !== '.' ? file.unstaged : undefined}
          {@const both = !file.conflict && file.staged !== '.' && file.unstaged !== '.'}
          {@const partial = !operationActive && !!overrides.get(file.path)?.lines.length && file.unstaged !== '.'}
          {@const planned = !both && (plannedPaths.has(file.path) || partial)}
          {@const pathCopy = copyFilePath(file.path, copyText)}
          {@const toggleMenu = (event: MouseEvent | KeyboardEvent) => toggleTreeMenu(event, { kind: 'file', file })}
          <div class="file-row" class:active={selected?.key === key}>
            {#if file.conflict || resolvedOnly}
              <span class="file-check-spacer" aria-hidden="true"></span>
            {:else}
              <CheckButton checked={both || partial ? 'mixed' : planned || file.staged !== '.'} {planned} disabled={busy && reasons.busy} pending={staging}
                label={file.path + (plannedPaths.has(file.path) || planned ? ' をステージ予定から外す' : file.unstaged === '.' ? ' を Unstage' : ' を Stage')}
                title={partial ? '一部の行がステージ予定' : plannedPaths.has(file.path) ? 'ステージ予定（コミット時に Stage）' : both ? '残りの変更を Stage' : undefined}
                onclick={() => toggleFile(file)} />
            {/if}
            <button class="file-name quiet" data-tooltip={file.path} aria-pressed={selected?.key === key} aria-haspopup="menu" onclick={event => {
                event.currentTarget.focus({ preventScroll: true })
                if (selected?.key === key || treeMenu.current?.anchor === event.currentTarget) toggleMenu(event)
                else select(file, key)
              }}
              data-copy-value={pathCopy['data-copy-value']} data-copy-label={pathCopy['data-copy-label']} oncopy={pathCopy.oncopy}
              oncontextmenu={toggleMenu}
              onkeydown={event => {
                if (!pathCopy.keydown(event) && isContextMenuKey(event)) toggleMenu(event)
              }}>
              <span class="file-path truncate">{label}</span>
              {#if status}<FileStatus kind={status} />{/if}
            </button>
          </div>
        {/snippet}
      </FileTree>
      {#if !files.length}<p class="list-empty muted" transition:slideView>変更ファイルはありません</p>{/if}
    </div>
    <div class="composer">
      {#if planSyncError}<p role="alert" transition:slideView>{planSyncError}</p>{/if}
      {#if operationActive}
        <div class="operation-summary" transition:slideView>
          {#if conflicts}
            <button type="button" class="conflict-jump" data-tooltip="最初の未解決ファイルに移動" onclick={() => focusFirstConflict(true)}>
              <Icon name="merge" size={14} />{conflicts}件コンフリクト中
            </button>
          {:else}
            <span>{editedResolutions.size ? '解決後の編集 ' + editedResolutions.size + ' ファイル' : 'すべて解決済み'}</span>
          {/if}
        </div>
      {/if}
      <button type="button" class="commit-action commit-button shortcut-button"
        {...primaryReason ? unavailable(primaryReason) : pendingUnavailable(staging && reasons.staging)} aria-keyshortcuts={executeShortcut.aria} onclick={executePrimary}>
        <span class="shortcut-button-label">
          {#if snapshot.operation}<Icon name="check" />{continueLabel}
          {:else}<Icon name="commit" />Commit <span>({commitCount})</span>{/if}
        </span>
        <EnterShortcut />
      </button>
    </div>
  </aside>
  <section class="detail changes-detail" aria-busy={loading || diffPending}>
    {#if presented}
      {@const file = presented.file}
      <header class="panel-title diff-title">
        <Icon name="file" />
        <h2 class="copyable" data-tooltip={file.path}>{file.path}</h2>
        <Dropdown compact icon="more" label="ファイル操作" title="ファイル操作" items={fileActions(file)} disabled={loading && reasons.diff} />
        {#if !detail}
          <DiffViewButtons view={diffView} />
        {/if}
        <CopyButton value={file.path} label="相対パス" {copyText} />
      </header>
      <div class="loading-body motion-region" bind:this={detailRegion} aria-busy={loading}>
        <div class="detail-content" bind:this={detailContent}>
          {#if editedResolutions.has(file.path)}
            <div class="resolution-edits" transition:slideView><span>解決後に未ステージの編集があります</span>
              <button {...unavailable(busy && reasons.busy, staging && reasons.staging, (diffPending || loading) && reasons.diff)} onclick={() => stage(file, false)}>編集を Stage</button></div>
          {/if}
          {#if file.submodule}
            {#key presented.key}
              <SubmoduleDiff root={snapshot.root} {revision} {file}
                busy={reasonOf(busy && reasons.busy, staging && reasons.staging, loading && reasons.diff)}
                open={openSubmodule} inspect={() => inspectSubmodule(file.path)}
                choose={action => changeConflict(file, action)} useCheckout={useSubmoduleCheckout} />
            {/key}
          {:else if file.conflict && !conflictInput}
            <div class="conflict-tools">
              <button class="tone-conflict" {...unavailable(busy && reasons.busy, staging && reasons.staging, (diffPending || loading) && reasons.diff)}
                onclick={() => changeConflict(file, 'accept_current')}>取り込まない</button>
              <button class="tone-conflict" {...unavailable(busy && reasons.busy, staging && reasons.staging, (diffPending || loading) && reasons.diff)}
                onclick={() => changeConflict(file, 'accept_incoming')}>取り込む</button>
            </div>
          {/if}
          {#if stalePlanPath === file.path}<p class="plan-notice" role="status" transition:slideView>差分の更新で行のステージ予定を解除したため、対象の行を選び直してください</p>{/if}
          {#if detail}
            <div class="empty compact copyable appear">{detail}</div>
          {:else if presented.resolvedOnly}
            <div class="empty compact">解決済み · HEAD との差分なし</div>
          {:else}
            <DiffView bind:this={diffView} fileKey={presented.key} patch={previewPatch} sections={previewPatch === undefined ? sections : undefined}
              conflict={conflictInput} planned={plannedLines}
              busy={reasonOf(busy && reasons.busy, staging && reasons.staging, (diffPending || loading) && reasons.diff)}
              loadContext={file.submodule || previewPatch !== undefined ? undefined : loadPresentedContext}
              media={file.conflict || previewPatch !== undefined ? undefined
                : mediaPreview(file.path, api.fileVersions(null, file.path, file.oldPath), sections)}
              onstage={(section, indexes, state) => toggleLines(file, section, indexes, state)}>
              {#snippet renderControl(control: ConflictControl, pending: Reason)}
                <ConflictActions {control} {branch} branches={snapshot.branches} busy={pending}
                  choose={chooseConflict} edit={editConflict} />
              {/snippet}
            </DiffView>
          {/if}
        </div>
      </div>
    {:else if !snapshot.changes.length}
      <div class="empty"><Icon name="changes" size={30} /><h2>作業ツリーに変更はありません</h2></div>
    {/if}
    <LoadingSpinner pending={loading} label="差分を読み込み中" />
  </section>
</div>
{#if menu}
  {@const target = menu.item}
  {#key menu}<MenuPanel items={target.kind === 'file' ? fileActions(target.file) : bulkActions(target.path)}
    title={target.kind === 'file' ? target.file.path : target.path} anchor={menu.anchor} anchorEdge="right" close={treeMenu.close} />{/key}
{/if}

<style>
  .changes-title { justify-content: flex-start; gap: 10px; }
  .file-name, .file-list :global(button.directory) { font-weight: normal; }
  .changes-actions { display: flex; align-items: center; gap: 4px; margin-left: auto; }
  .file-list { padding: 5px 6px; scrollbar-gutter: stable; }
  .file-row { padding: 0 7px 0 8px; border-radius: 2px; gap: 3px; }
  .file-row:not(.active):hover { background: #151515; }
  .file-check-spacer { flex: 0 0 16px; }
  .file-name { gap: 8px; justify-content: space-between; height: 28px; min-height: 28px; border-radius: 2px; padding: 0 4px 0 7px; }
  .file-name:hover:not(:disabled) { background: transparent; }
  .file-path { flex: 1; color: var(--text); text-align: left; }
  .list-empty { margin: 12px; font-size: 12px; }
  .commit-button { width: 100%; min-height: 35px; }
  .conflict-jump {
    border-radius: 999px; padding: 3px 10px; color: var(--accent-ink); background: var(--color-conflict);
    box-shadow: 0 3px 8px #0008; white-space: nowrap;
  }
  .conflict-jump:hover { background: color-mix(in srgb, var(--color-conflict) 85%, white); }
  .conflict-jump:active { background: color-mix(in srgb, var(--color-conflict) 90%, black); }
  .resolution-edits { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 4px 10px; border-bottom: 1px solid var(--line); }
  .plan-notice { padding: 7px 13px; margin: 0; color: var(--color-change); }
  .changes-detail { position: relative; }
  .diff-title { justify-content: flex-start; }
  .diff-title h2 { flex: 1; }
  .detail > .loading-body { min-height: 0; }
  .detail-content { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .conflict-tools { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 4px 10px; border-bottom: 1px solid var(--line); }
  .loading-body[aria-busy="true"] > .detail-content { pointer-events: none; }
</style>
