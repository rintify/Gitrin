<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import { listen, TauriEvent, type EventTarget } from '@tauri-apps/api/event'
  import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
  import * as api from './lib/api'
  import type { Action, Draft, GithubAccount, Search, Snapshot } from './lib/api'
  import Avatar from './lib/ui/Avatar.svelte'
  import Changes from './lib/changes/Changes.svelte'
  import type { LinePlan } from './lib/changes/linePlan'
  import SubmoduleControls from './lib/submodules/SubmoduleControls.svelte'
  import { submoduleOperation, switchSubmodule as openFamilyMember, type Submodule, type SubmoduleAction } from './lib/submodules/api'
  import { confirmDiscard } from './lib/changes/confirmDiscard'
  import { editedResolutionPaths, isEmptyPick } from './lib/changes/conflictState'
  import Timeline from './lib/history/Timeline.svelte'
  import type { PulledHistory } from './lib/history/CommitList.svelte'
  import { jobs, type Job } from './lib/ai/api'
  import AiPrompt from './lib/ai/AiPrompt.svelte'
  import Graph from './lib/graph/Graph.svelte'
  import type { GraphLocation } from './lib/graph/graphTargets'
  import RecentWorktrees from './lib/worktrees/RecentWorktrees.svelte'
  import RepositoryButton from './lib/worktrees/RepositoryButton.svelte'
  import WorktreeMenu from './lib/worktrees/WorktreeMenu.svelte'
  import SelectMenu from './lib/ui/SelectMenu.svelte'
  import SyncButton from './lib/ui/SyncButton.svelte'
  import Icon from './lib/ui/Icon.svelte'
  import Modal from './lib/ui/Modal.svelte'
  import Dialogs from './lib/ui/Dialogs.svelte'
  import CommitDialog from './lib/commits/CommitDialog.svelte'
  import GithubDialog from './lib/github/GithubDialog.svelte'
  import LoadingSpinner from './lib/ui/LoadingSpinner.svelte'
  import { askConfirm, askText, commitDialog } from './lib/ui/dialog'
  import { replaceClipboardText, type CopyText } from './lib/clipboard'
  import { fadeView, slideView } from './lib/ui/motion'
  import { horizontalTabSwipe } from './lib/ui/horizontalTabSwipe'
  import { remoteTipKey } from './lib/repositoryRefs'
  import { commandShortcut, executeShortcut } from './lib/ui/shortcuts'
  import { textInputAttributes } from './lib/ui/textInputAttributes'
  import { reasonOf, reasons, unavailable } from './lib/ui/unavailable'

  const pages = ['Changes', 'History', 'Graph'] as const
  type Page = typeof pages[number]
  type WorkspaceMode = 'open' | 'init' | 'clone'
  let snapshot = $state.raw<Snapshot | null>(null)
  let aiJobs = $state.raw<Job[]>([])
  let aiVersion = 0
  const aiPrompt = $derived(aiJobs.find((job): job is Job & { prompt: NonNullable<Job['prompt']> } => job.prompt !== null))
  const aiOids = $derived.by(() => {
    if (!snapshot) return new Set<string>()
    const roots = new Set([snapshot.root, ...snapshot.worktrees.map(tree => tree.path)])
    return new Set(aiJobs.filter(job => roots.has(job.root)).map(job => job.oid))
  })
  let recent = $state.raw<string[]>([])
  let page = $state<Page>('Changes')
  let shownPage = $state<Page>('Changes')
  let slideDirection = $state<0 | -1 | 1>(0)
  let pendingSlide = false
  let leavingPage = $state<Page>()
  const loadedPages = new Set<Page>(['Changes'])
  let historySearch = $state.raw<Search>({ kind: 'text', query: '' })
  let pulledHistory = $state.raw<PulledHistory>()
  let searchRequested = false
  let searchTask = Promise.resolve()
  let communication = $state(false)
  let communicationVersion = 0
  let github = $state.raw<GithubAccount | null>(null)
  let githubOpen = $state(false)
  let githubChecking = $state(false)
  let githubError = $state('')
  let publishOpen = $state(false)
  let publishName = $state('')
  let publishPrivate = $state(true)
  let publishError = $state('')
  // The GitHub repository this dialog created whose first Push has not finished yet.
  let publishCreated = $state('')
  let draft = $state<Draft>({ title: '', body: '' })
  let revision = $state(0)
  let busy = $state(false)
  let staging = $state(false)
  let activeSync = $state<{ kind: 'fetch' | 'pull' | 'push'; progress: number | null } | null>(null)
  let pushing = $state(false)
  const interruptedPushes = new SvelteMap<string, api.PushAfterPull>()
  let logs = $state.raw<{ id: number; text: string; error: boolean; time: string }[]>([])
  let logId = 0
  let logOpen = $state(false)
  let failureUnread = $state(false)
  let actionLabel = $state('')
  let initial = $state(true)
  let locate = $state.raw<GraphLocation | null>(null)
  let changesPanel = $state<Changes>()
  let guidance = $state<{ reason: string; paths: string[]; target: string | null; family?: boolean } | null>(null)
  let conflictRequest = $state(0)
  let modules = $state<SubmoduleControls>()
  let submoduleRevision = $state(0)
  let worktreeRevision = $state(0)
  let worktreeTimer: ReturnType<typeof setTimeout>
  let submoduleTimer: ReturnType<typeof setTimeout>
  let submoduleRunning = $state(false)
  let familyTarget: { root: string; page: Page; oid?: string } | undefined
  const checkoutPlans = new Map<string, api.OperationPlan>()
  const checkoutSelections = new Map<string, SvelteMap<string, LinePlan | null>>()
  let cloneSubmodules = $state(false)
  let mode = $state<WorkspaceMode>('open')
  let path = $state('')
  let url = $state('')
  let remote = $state('')
  let workspaceOpen = $state(false)
  let picking = $state(false)
  let request = 0
  let stamp = 0
  let refreshTimer: ReturnType<typeof setTimeout>
  let toast = $state('')
  let toastTimer: ReturnType<typeof setTimeout>
  const benchmark = new URLSearchParams(location.search).get('benchmark')
  let graphMeasured = false
  let ready = false
  let unpushedCount = $state(0)
  let otherUnpushedCount = $state(0)
  const unpushedHead = $derived(snapshot?.head)
  const unpushedRoot = $derived(snapshot?.root)
  const remoteTips = $derived(snapshot ? remoteTipKey(snapshot.branches) : '')
  const otherLocalTips = $derived(snapshot?.branches
    .filter(branch => !branch.remote && branch.oid !== unpushedHead)
    .map(branch => branch.oid).join('\n') ?? '')
  const local = $derived(snapshot?.branches.find(branch => branch.reference === snapshot?.branch))
  const selectedRemote = $derived(snapshot?.remotes.includes(remote) ? remote : snapshot?.remotes[0] ?? '')
  const remoteName = $derived(local?.upstreamRemote ?? selectedRemote)
  const remoteRef = $derived(local?.upstreamRef ?? snapshot?.branch ?? '')
  const remoteLabel = $derived(remoteName && remoteRef ? remoteName + '/' + api.shortRef(remoteRef) : '')
  const availableSync = $derived.by((): 'pull' | 'push' | null => {
    if (!snapshot?.branch || !snapshot.head || !remoteLabel || !snapshot.remotes.includes(remoteName)
      || snapshot.operation || snapshot.changes.some(file => file.conflict)) return null
    if (snapshot.behind) return local?.upstream ? 'pull' : null
    return snapshot.ahead === null || snapshot.ahead > 0 ? 'push' : null
  })
  const githubPublish = $derived(!!snapshot && !snapshot.remotes.length)
  // Why the current branch cannot be sent or received at all, whatever the remote state is.
  const branchSyncBlocked = $derived(reasonOf(
    !snapshot?.branch && reasons.detached,
    !snapshot?.head && reasons.noCommit,
    !!snapshot?.operation && reasons.operation(snapshot.operation),
    !!snapshot?.changes.some(file => file.conflict) && reasons.conflicts))
  const publishGithubReason = $derived(reasonOf(!communication && reasons.offline, branchSyncBlocked,
    busy && reasons.busy, staging && reasons.staging))
  const canPublishGithub = $derived(githubPublish && !publishGithubReason)
  const historySync = $derived(activeSync && activeSync.kind !== 'fetch'
    ? activeSync.kind : !busy && !staging ? availableSync : null)
  const historySyncReason = $derived(githubPublish ? publishGithubReason : reasonOf(
    !communication && reasons.offline, busy && reasons.busy, staging && reasons.staging, branchSyncBlocked,
    (!remoteLabel || !snapshot?.remotes.includes(remoteName)) && '送受信先のリモートブランチがありません',
    !!snapshot?.behind && !local?.upstream && '上流ブランチが設定されていないため Pull できません',
    !historySync && '送受信するコミットはありません',
    availableSync !== historySync && reasons.busy))
  const repoRoot = $derived(snapshot?.worktrees[0]?.path ?? snapshot?.root ?? '')
  const repoName = $derived(api.basename(repoRoot))
  const publishResuming = $derived(!!publishCreated && !!snapshot?.remotes.length
    && publishCreated === (github?.account?.login ?? '') + '/' + publishName.trim())
  const publishNameValid = $derived(/^[a-z\d_.-]{1,100}$/i.test(publishName.trim()) && !['.', '..'].includes(publishName.trim()))
  const branchName = $derived(api.shortRef(snapshot?.branch ?? null) ||
    (snapshot?.head ? api.shortOid(snapshot.head) + ' · detached' : '新しい履歴'))
  const mac = navigator.platform.startsWith('Mac')
  const canSkipOperation = $derived(['rebase', 'cherry-pick', 'revert', 'am'].includes(snapshot?.operation ?? ''))

  const editedResolutions = $derived(editedResolutionPaths(snapshot))
  const skipEmpty = $derived(isEmptyPick(snapshot))
  const pendingPush = $derived(pushForPull(snapshot))
  const continueLabel = $derived(pendingPush ? pendingPush.integration.kind === 'rebase' ? 'リベースを続けて Push' : 'マージを完了して Push'
    : skipEmpty ? '変更なしでスキップ' : snapshot?.operation === 'merge' ? 'マージを完了'
    : snapshot?.operation === 'stash' ? 'Stash 適用を完了' : snapshot?.operation + ' を続行')

  function pushForPull(current: Snapshot | null) {
    if (!current) return null
    const pending = interruptedPushes.get(current.root)
    if (!pending) return null
    const { integration, target } = pending
    if (integration.kind === 'rebase') {
      return current.operation === 'rebase' && current.rebase?.onto === integration.onto
        && current.rebase.target.head === target.head && current.rebase.target.branch === target.branch ? pending : null
    }
    return current.operation === 'merge' && current.head === target.head && current.branch === target.branch
      && current.mergeHeads.length === integration.heads.length
      && current.mergeHeads.every((oid, index) => oid === integration.heads[index]) ? pending : null
  }

  function continueOperation() {
    return skipEmpty ? finishOperation('skip', true) : run({ kind: 'continue' })
  }

  function swipePage(direction: -1 | 1) {
    const next = pages[pages.indexOf(page) + direction]
    if (next) selectTab(next)
  }

  function selectTab(next: Page) {
    selectPage(next, true)
  }

  function showPage(next: Page) {
    if (next === shownPage) return
    const direction = pages.indexOf(next) > pages.indexOf(shownPage) ? 1 : -1
    slideDirection = pendingSlide ? direction : 0
    leavingPage = pendingSlide ? shownPage : undefined
    shownPage = next
  }

  function selectPage(next: Page, slide = false) {
    pendingSlide = slide
    if (next !== 'Graph') locate = null
    page = next
    if (loadedPages.has(next)) showPage(next)
  }

  function pageReady(ready: Page, root: string) {
    if (root !== snapshot?.root) return
    loadedPages.add(ready)
    if (page === ready) showPage(ready)
  }

  function showChanges(selectConflict: boolean) {
    if (selectConflict) conflictRequest++
    selectPage('Changes')
  }

  let requestedChangesRoot: string | null = null

  async function showWorktreeChanges(path: string) {
    if (snapshot?.root === path) {
      showChanges(snapshot.changes.some(file => file.conflict))
      return
    }
    if (busy || staging) return
    requestedChangesRoot = path
    if (!await openWorktree(path, false, true) && requestedChangesRoot === path) requestedChangesRoot = null
  }

  $effect(() => {
    const head = unpushedHead
    const root = unpushedRoot
    remoteTips
    if (!head || !root) { unpushedCount = 0; return }
    let active = true
    void api.unpushedCount(head).then(count => { if (active) unpushedCount = count })
      .catch(error => { if (active) console.error(error) })
    return () => { active = false }
  })

  $effect(() => {
    const root = unpushedRoot
    const head = unpushedHead ?? null
    remoteTips
    if (!root || !otherLocalTips) { otherUnpushedCount = 0; return }
    let active = true
    void api.otherUnpushedCount(head).then(count => { if (active) otherUnpushedCount = count })
      .catch(error => { if (active) console.error(error) })
    return () => { active = false }
  })

  onMount(() => {
    let destroyed = false
    const callbacks: (() => void)[] = []
    const subscribe = <T,>(name: string, callback: (payload: T) => void,
      { ready, target }: { ready?: () => void; target?: EventTarget } = {}) => {
      listen<T>(name, event => callback(event.payload), { target }).then(stop => {
        if (destroyed) stop()
        else { callbacks.push(stop); ready?.() }
      }).catch(report)
    }
    const updateAiJobs = () => {
      const version = ++aiVersion
      void jobs().then(result => { if (!destroyed && version === aiVersion) aiJobs = result }).catch(() => {})
    }
    subscribe('ai-changed', updateAiJobs, { ready: updateAiJobs })
    subscribe('repo-opened', () => { void refresh() })
    subscribe<{ paths: string[] }>(TauriEvent.DRAG_DROP, ({ paths }) => {
      if (paths.length === 1) void openDropped(paths[0])
    }, { target: { kind: 'WebviewWindow', label: getCurrentWebviewWindow().label } })
    subscribe<string>('app-menu', item => {
      switch (item) {
        case 'edit-copy': {
          const target = document.activeElement?.closest<HTMLElement>('[data-copy-label]')
          if (target?.dataset.copyLabel &&
              !document.querySelector('dialog[open]') && window.getSelection()?.isCollapsed !== false) {
            copyText(target.dataset.copyValue ?? '', target.dataset.copyLabel)
          } else {
            void api.copyClipboard(null).catch(report)
          }
          break
        }
        case 'workspace-open': if (!busy) workspace('open'); break
        case 'workspace-clone': if (!busy) { if (communication) workspace('clone'); else report(offlineMessage) } break
        case 'workspace-init': if (!busy) workspace('init'); break
        case 'repo-github': if (snapshot) void api.external('repo').catch(report); break
        case 'repo-pr': if (snapshot) void api.external('pr').catch(report); break
        case 'repo-log': openLog(); break
      }
    })
    subscribe('repo-updated', () => schedule())
    subscribe('worktrees-updated', () => {
      clearTimeout(worktreeTimer)
      worktreeTimer = setTimeout(() => worktreeRevision++, 300)
    })
    subscribe('submodules-updated', () => {
      clearTimeout(submoduleTimer)
      submoduleTimer = setTimeout(() => { if (!document.hidden && !busy) submoduleRevision++ }, 140)
    })
    subscribe<Search>('history-search-updated', search => {
      if (page === 'History' && searchRequested) historySearch = search
    })
    subscribe<boolean>('network-changed', enabled => {
      communicationVersion++
      communication = enabled
      if (!enabled) {
        githubError = ''
        publishOpen = false
      }
    }, {
      ready: () => {
        const version = communicationVersion
        void api.communicationEnabled().then(enabled => {
          if (!destroyed && version === communicationVersion) communication = enabled
        }).catch(report)
      }
    })
    subscribe<string>('network-error', report)
    subscribe('show-conflicts', async () => { await refresh(); logOpen = false; showChanges(true) })
    subscribe<string>('show-worktree-changes', async path => {
      requestedChangesRoot = path
      await refresh()
    })
    const focus = () => schedule()
    window.addEventListener('focus', focus)
    document.addEventListener('visibilitychange', focus)
    void refresh()
    return () => {
      destroyed = true
      clearTimeout(refreshTimer)
      clearTimeout(submoduleTimer)
      clearTimeout(worktreeTimer)
      clearTimeout(toastTimer)
      callbacks.forEach(stop => stop())
      window.removeEventListener('focus', focus)
      document.removeEventListener('visibilitychange', focus)
    }
  })

  $effect(() => {
    if (page !== 'History') return
    return closeSearch
  })

  function updateGithub(status: GithubAccount) {
    github = status
    githubError = ''
  }

  const offlineMessage = '通信はオフです\nメニューバーの通信設定からオンにできます'

  async function refreshGithub(force = false) {
    if (!communication || githubChecking || (!force && github?.account)) return
    const version = communicationVersion
    githubChecking = true
    githubError = ''
    try {
      const status = await api.githubAccount()
      if (version === communicationVersion) updateGithub(status)
    }
    catch (error) { if (version === communicationVersion) { github = null; githubError = String(error) } }
    finally { githubChecking = false }
  }

  function showGithub() {
    githubOpen = true
    void refreshGithub()
  }

  function openSearch(event: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const { right, top } = event.currentTarget.getBoundingClientRect()
    searchRequested = true
    searchTask = searchTask.then(() => {
      if (page === 'History' && searchRequested) return api.openHistorySearch(right, top, historySearch)
    }).catch(report)
  }

  function closeSearch() {
    if (!searchRequested) return
    searchRequested = false
    searchTask = searchTask.then(api.closeHistorySearch).catch(report)
  }

  function showFileHistory(query: string) {
    selectPage('History')
    setHistorySearch({ kind: 'path', query })
  }

  function setHistorySearch(search: Search) {
    closeSearch()
    historySearch = search
  }

  function schedule() {
    clearTimeout(refreshTimer)
    refreshTimer = setTimeout(() => { if (!busy && !staging && !document.hidden && document.hasFocus()) void refresh() }, 140)
  }

  async function refresh({ committedRoot, pulled }: {
    committedRoot?: string; pulled?: Omit<PulledHistory, 'after'>
  } = {}) {
    const token = ++request
    try {
      const next = await api.snapshot()
      const paths = next ? [] : await api.recentWorktrees()
      if (token === request && committedRoot && next?.root === committedRoot && snapshot?.root === committedRoot) {
        await changesPanel?.animateCommittedFiles(next)
      }
      if (token === request) {
        const opened = next && (next.root !== snapshot?.root || next.repository !== snapshot?.repository)
        const switchedWorktree = !!(opened && snapshot && snapshot.repository === next.repository)
        const selectedFamily = opened && familyTarget?.root === next.root ? familyTarget : undefined
        if (opened) {
          slideDirection = 0
          pendingSlide = false
          leavingPage = undefined
          const plan = changesPanel?.operationPlan()
          if (plan) checkoutPlans.set(plan.root, plan)
          if (!selectedFamily) familyTarget = undefined
          guidance = null
          branchCommitResult = null
          draft = { title: '', body: '' }
          commitDialog.set(null)
          remote = ''
          publishOpen = false
          locate = null
          unpushedCount = 0
          otherUnpushedCount = 0
          if (!switchedWorktree || selectedFamily) {
            historySearch = { kind: 'text', query: '' }
            loadedPages.clear()
            loadedPages.add('Changes')
            shownPage = selectedFamily?.page ?? 'Changes'
            selectPage(shownPage)
          }
        }
        if (next && !pushForPull(next)) interruptedPushes.delete(next.root)
        if (opened || next?.head !== snapshot?.head) {
          pulledHistory = pulled && !opened && next?.head && next.root === pulled.root &&
            snapshot?.head === pulled.before && shownPage === 'History' && page === 'History'
            ? { ...pulled, after: next.head } : undefined
        }
        snapshot = next
        if (!next) recent = paths
        revision++
        if (selectedFamily) {
          familyTarget = undefined
          if (selectedFamily.oid) showGraph(selectedFamily.oid)
        }
        if (opened && next.changes.some(file => file.conflict)) {
          if (!switchedWorktree && !selectedFamily) showChanges(true)
          else if (page === 'Changes') conflictRequest++
        }
        if (next && requestedChangesRoot === next.root) {
          requestedChangesRoot = null
          showChanges(next.changes.some(file => file.conflict))
        }
        if (next && !ready) {
          ready = true
          await tick()
          requestAnimationFrame(() => {
            performance.mark('gitrin-changes-ready')
            if (benchmark) {
              void api.benchmarkReady('changes')
              if (benchmark === 'graph') selectPage('Graph')
            }
          })
        }
      }
    } catch (failure) { if (token === request) report(failure) }
    finally { if (token === request) initial = false }
  }

  function log(text: string, error = false) {
    logs = [{ id: ++logId, text, error, time: new Date().toLocaleTimeString('ja-JP', { hour12: false }) }, ...logs.slice(0, 79)]
  }

  function report(failure: unknown) {
    log(String(failure), true)
    failureUnread = true
    logOpen = true
  }

  const copyText: CopyText = async (value, label, event) => {
    try {
      if (event) {
        if (window.getSelection()?.isCollapsed === false || !replaceClipboardText(event, value)) return
      } else if (mac) {
        await api.copyClipboard(value)
      } else {
        let copied = false
        const copy = (transfer: ClipboardEvent) => {
          transfer.stopImmediatePropagation()
          copied = replaceClipboardText(transfer, value)
        }
        document.addEventListener('copy', copy, { capture: true, once: true })
        try { document.execCommand('copy') }
        finally { document.removeEventListener('copy', copy, true) }
        if (!copied) await navigator.clipboard.writeText(value)
      }
      toast = label + 'をコピーしました'
      clearTimeout(toastTimer)
      toastTimer = setTimeout(() => { toast = '' }, 2400)
    } catch (error) { report('コピーできませんでした\n' + String(error)) }
  }

  function openLog() { logOpen = true; failureUnread = false }
  function closeLog() { logOpen = false; failureUnread = false }

  async function performAction(action: Action, plan?: api.OperationPlan) {
    const kind = action.kind === 'continue_push' ? 'push' : action.kind
    if (kind !== 'fetch' && kind !== 'pull' && kind !== 'push') return api.operation(action, plan)

    activeSync = { kind, progress: null }
    if (kind === 'push') pushing = true
    const sync = activeSync
    try {
      return await api.operation(action, plan, progress => { sync.progress = progress })
    } finally {
      activeSync = null
    }
  }

  let branchCommitResult = $state<{ name: string; root: string; head: string | null; branch: string | null; notice: string | null } | null>(null)

  async function moveAfterBranchCommit() {
    const result = branchCommitResult
    if (!result || busy || staging || snapshot?.root !== result.root || snapshot.changes.length) return
    branchCommitResult = null
    await run({ kind: 'move_after_branch_commit', name: result.name, head: result.head, branch: result.branch })
  }

  async function run(action: Action, onError?: (error: string) => void) {
    if (busy || staging) return false
    const root = snapshot?.root
    const previousHead = snapshot?.head
    const affectsSubmodules = ['move', 'move_after_branch_commit', 'pull', 'push', 'continue', 'continue_push'].includes(action.kind)
    const stage = action.kind === 'stage' || action.kind === 'stage_files'
    const actionName = ({
      stage: action.kind === 'stage' && action.staged ? 'Unstage' : 'Stage',
      stage_files: action.kind === 'stage_files' && action.staged ? 'Unstage' : 'Stage',
      reset_tracking: '追跡対象をリセット',
      ignore_path: '追跡から除外',
      commit: action.kind === 'commit' && action.amend ? 'Amend' : 'Commit',
      commit_new_branch: '新規ブランチにコミット',
      move_after_branch_commit: '新規ブランチへ移動',
      reword: 'コミットメッセージの変更',
      edit_branch: 'ブランチを編集',
      delete_branch: 'ブランチを削除',
      add_worktree: 'ワークツリーを作成',
      remove_worktree: 'ワークツリーを削除',
      revert_through: 'ここまで Revert',
      discard_all: '変更を破棄', move: '移動', merge: 'マージ', resolve: '競合を解決',
      stage_all_changes: action.kind === 'stage_all_changes' && action.unstage ? '競合を含めてすべて Unstage' : '競合を含めてすべて Stage',
      conflict_file: '競合ファイルを更新',
      reopen_conflict: '競合を未解決に戻す',
      accept_all_conflicts: action.kind === 'accept_all_conflicts' && action.incoming ? 'すべて取り込む' : 'すべて取り込まない',
      continue: pendingPush ? continueLabel : '操作を続行', continue_push: '現在の適用をスキップして Push',
      abort: '操作を中止', skip: '現在の適用をスキップ', quit: '操作状態を終了',
    } as Record<string, string>)[action.kind] ?? action.kind.split('_').map(part => part[0].toUpperCase() + part.slice(1)).join(' ')
    const label = 'directory' in action && action.directory ? action.directory + ' · ' + actionName : actionName
    const prepare = ['merge', 'cherry_pick', 'revert', 'revert_through', 'pull', 'push', 'move'].includes(action.kind)
    const plan = prepare ? changesPanel?.operationPlan() : undefined
    guidance = null
    if (stage) staging = true
    else {
      busy = true
      actionLabel = label
    }
    if (action.kind !== 'discard_all') log(label + ' を開始')
    let committedRoot: string | undefined
    let pulled: Omit<PulledHistory, 'after'> | undefined

    try {
      if (action.kind === 'continue') {
        const shown = snapshot
        const current = await api.snapshot()
        if (!current?.operation || current.root !== shown?.root || current.head !== shown.head
            || current.operation !== shown.operation || isEmptyPick(current)) return false
        const edited = editedResolutionPaths(current)
        if (edited.size) {
          const message = current.operation === 'stash' ? '編集を未ステージのまま残して Stash 適用を完了しますか？'
            : '作業ファイルの編集は含まれません\nステージ済みの内容で続行しますか？'
          if (!await askConfirm([...edited, message].join('\n'), true)) return false
        }
        const pending = pushForPull(current)
        action = pending
          ? { kind: 'continue_push', expected_changes: current.changeVersion, pending }
          : { kind: 'continue', expected_changes: current.changeVersion }
      }
      let result = action.kind === 'discard_all' && root !== undefined
        ? await confirmDiscard(root, action, () => snapshot?.root === root)
        : await performAction(action, plan)
      if (!result) return false
      if (result.outcome.kind === 'name_branch' && plan) {
        const name = await askText('変更を保存する新しいブランチ名')
        if (!name?.trim()) return false
        plan.save_branch = name.trim()
        result = await performAction(action, plan)
      }
      if (result.saved) log('操作前の変更を ' + api.shortOid(result.saved) + ' に保存')
      if (result.outcome.kind === 'organize') {
        guidance = result.outcome
        log(guidance.reason)
        if (!guidance.target) {
          logOpen = false
          showChanges(false)
          if (guidance.paths[0]) changesPanel?.focusPath(guidance.paths[0])
        }
        return false
      }
      if (result.outcome.kind === 'conflicts') {
        log(label + ' · 競合の解決待ち')
        if (!result.worktree || result.worktree === snapshot?.root) {
          if (result.push_after_pull && root && root === snapshot?.root) {
            interruptedPushes.set(root, result.push_after_pull)
          }
          await refresh()
          logOpen = false
          showChanges(true)
        }
        return false
      }
      if (result.draft) draft = result.draft
      if (result.outcome.kind === 'discarded_with_submodules') {
        guidance = { reason: 'サブモジュールに変更が残っています', paths: result.outcome.paths, target: null }
        log(guidance.reason + '\n' + guidance.paths.join('\n'))
      }
      if (result.notice) log(result.notice)
      if ((action.kind === 'commit' && !action.amend) || action.kind === 'commit_new_branch') {
        committedRoot = root
        commitDialog.set(null)
      }
      if (action.kind === 'pull' && result.outcome.kind === 'completed' && root && previousHead) {
        pulled = { root, before: previousHead }
      }
      if (action.kind === 'commit_new_branch' && root) {
        branchCommitResult = { name: action.name, root, head: action.head, branch: action.branch, notice: result.notice }
      }
      log(label + ' が完了')
      return true
    } catch (failure) {
      if (onError) {
        log(String(failure), true)
        onError(String(failure))
      } else report(failure)
      return false
    } finally {
      await refresh({ committedRoot, pulled })
      const current = snapshot
      if (affectsSubmodules && root && previousHead && current?.root === root && current.head !== previousHead && !current.operation) {
        void modules?.parentMoved(root, previousHead)
      }
      pushing = false
      if (stage) staging = false
      else {
        busy = false
        actionLabel = ''
      }
    }
  }

  async function browseWorkspace() {
    if (picking) return
    picking = true
    try {
      const picked = await api.pickFolder(snapshot?.root ?? null)
      if (!picked) return
      if (mode !== 'clone') { path = picked; return }
      const suggested = url.trim().replace(/\/$/, '').split(/[/:]/).at(-1)?.replace(/\.git$/, '') || 'repository'
      path = picked.replace(/[/\\]$/, '') + '/' + suggested
    } catch (error) { report(error) }
    finally { picking = false }
  }

  function workspace(next: WorkspaceMode) {
    mode = next
    path = ''
    url = ''
    cloneSubmodules = false
    workspaceOpen = true
  }

  $effect(() => {
    if (!workspaceOpen || mode !== 'open') return
    let active = true
    void api.recentWorktrees().then(paths => { if (active) recent = paths })
      .catch(error => { if (active) report(error) })
    return () => { active = false }
  })

  function openRecentWorkspace(path: string) {
    void openWorkspace(path, 'open')
  }

  async function openDropped(target: string) {
    if (busy || staging) return
    try {
      const init = await api.workspaceNeedsInit(target)
      if (init && !await askConfirm(`「${api.basename(target)}」は Git リポジトリではありません。\nこのフォルダにリポジトリを作成しますか？`, true)) return
      await openWorkspace(target, init ? 'init' : 'open')
    } catch (error) { report(error) }
  }

  async function openWorkspace(target: string, method: WorkspaceMode, cloneUrl?: string) {
    if (!target || busy || staging) return
    busy = true
    actionLabel = method === 'clone' ? 'Clone' : method === 'init' ? 'Init' : 'リポジトリを開く'
    log(actionLabel + ' を開始')
    try {
      await api.openWorkspace(target, method, cloneUrl, method === 'clone' && cloneSubmodules)
      workspaceOpen = false
      log(actionLabel + ' が完了')
      await refresh()
    } catch (failure) { report(failure) }
    finally { busy = false; actionLabel = '' }
  }

  async function openWorktree(path: string, newWindow: boolean, showChanges = false) {
    if (busy || staging) return false
    busy = true
    actionLabel = 'ワークツリーを開く'
    try {
      const switched = await api.openWorktree(path, newWindow, showChanges)
      if (switched) await refresh()
      return true
    }
    catch (error) { report(error); return false }
    finally { busy = false; actionLabel = '' }
  }

  function selections(root: string) {
    let selected = checkoutSelections.get(root)
    if (!selected) {
      selected = new SvelteMap<string, LinePlan | null>()
      checkoutSelections.set(root, selected)
    }
    return selected
  }

  function savedSubmodulePlan(plan: api.OperationPlan) {
    if (plan.root === snapshot?.root) return changesPanel?.operationPlan() ?? plan
    const override = checkoutPlans.get(plan.root)
    if (override?.version === plan.version) return override
    return checkoutSelections.get(plan.root)?.size && override ? override : plan
  }

  async function switchFamily(path: string, oid?: string) {
    if (busy || staging || !snapshot) return false
    if (snapshot.root === path) {
      if (oid) showGraph(oid)
      return true
    }
    const expected = snapshot.root
    const plan = changesPanel?.operationPlan()
    if (plan) checkoutPlans.set(expected, plan)
    familyTarget = { root: path, page: oid ? 'Graph' : page, oid }
    busy = true
    actionLabel = 'リポジトリを切り替え'
    try {
      await openFamilyMember(path, expected)
      await refresh()
      return true
    } catch (error) {
      familyTarget = undefined
      report(error)
      return false
    } finally {
      busy = false
      actionLabel = ''
    }
  }

  async function runSubmodule(owner: string, action: SubmoduleAction, label: string) {
    if (busy || staging) throw new Error('別の操作が進行中です')
    busy = true
    submoduleRunning = true
    actionLabel = label
    log(label + ' を開始')
    try {
      const result = await submoduleOperation(owner, action)
      if (result.saved) log('操作前の変更を ' + api.shortOid(result.saved) + ' に保存')
      if (result.outcome.kind === 'completed') log(label + ' が完了')
      return result
    } catch (error) {
      log(String(error), true)
      throw error
    } finally {
      await refresh()
      submoduleRunning = false
      busy = false
      actionLabel = ''
    }
  }

  async function useSubmoduleCheckout(module: Submodule) {
    try { await runSubmodule(module.owner, { kind: 'use_checkout', module }, '子の現在位置で競合を解決') }
    catch (error) { report(error) }
  }

  async function finishOperation(kind: 'abort' | 'skip' | 'quit', empty = false) {
    const changeVersion = snapshot?.changeVersion
    const operation = snapshot?.operation
    const root = snapshot?.root
    const head = snapshot?.head
    if (!operation) return
    const resumePush = kind === 'skip' && pendingPush?.integration.kind === 'rebase' ? pendingPush : null
    const message = kind === 'skip'
      ? '現在のコミットやパッチの適用をスキップしますか？\nこの適用分の競合解消や編集が破棄されます'
        + (resumePush ? '\nリベースが完了したら Push します' : '')
      : kind === 'quit'
        ? '操作状態を終了しますか？\n作業ファイルとインデックスはその場に残ります'
        : operation === 'stash'
          ? 'Stash の適用を中止しますか？\n適用後に編集した追跡ファイルの変更も破棄されます'
          : '進行中の操作を中止しますか？'
    if (await askConfirm(message, empty) && snapshot?.root === root && snapshot?.head === head && snapshot?.operation === operation) {
      if (resumePush && changeVersion && pendingPush === resumePush) {
        await run({ kind: 'continue_push', pending: resumePush, expected_changes: changeVersion, skip: true })
      } else if (kind === 'skip' && !resumePush) await run({ kind, operation, expected_changes: empty ? changeVersion : undefined })
      else if (kind !== 'skip') await run(kind === 'abort' ? { kind } : { kind, operation })
    }
  }

  let planningPush = false
  async function sync(kind: 'pull' | 'push') {
    if (availableSync !== kind || busy || staging || planningPush) return
    const target = { remote: remoteName, reference: remoteRef }
    if (kind === 'pull') return run({ kind, ...target })
    const shown = snapshot
    if (!shown) return
    const publish = !local?.upstream
    const stillCurrent = () => !busy && !staging && availableSync === 'push'
      && snapshot?.root === shown.root && snapshot.branch === shown.branch && snapshot.head === shown.head
      && remoteName === target.remote && remoteRef === target.reference && publish === !local?.upstream
    planningPush = true
    try {
      const submodulePlan = await api.planSubmodulePush(target.remote, target.reference)
      if (!stillCurrent()) return
      const autosave = shown.changes.length ? '\nリモートの取り込みが必要な場合は、Pull と同じ手順でコミット予定の変更を保存します' : ''
      if (submodulePlan) {
        const entries = submodulePlan.entries.map(entry =>
          entry.path + ' · ' + entry.commit.slice(0, 8) + ' → ' + entry.destination + ' · ' + api.shortRef(entry.reference))
        const parent = submodulePlan.parentDestination + ' · ' + api.shortRef(target.reference)
        if (!await askConfirm('次のサブモジュールを Push してから、親リポジトリを Push しますか？\n\n'
          + entries.join('\n') + '\n\n親リポジトリ · ' + parent
          + (publish ? '\n親ブランチの upstream に設定します' : '') + autosave)) return
      } else if (publish && !await askConfirm(remoteLabel + ' へ Push し、upstream に設定しますか？' + autosave)) return
      if (stillCurrent()) return run({ kind, ...target, publish, submodule_plan: submodulePlan ?? undefined }, error => {
        report(error)
        const entry = submodulePlan?.entries.find(item => error.includes('サブモジュール ' + item.path + ' の Push'))
        if (entry) guidance = { reason: '子の Push を完了できませんでした', paths: [entry.path],
          target: shown.root + '/' + entry.path, family: true }
      })
    } catch (error) { report(error) }
    finally { planningPush = false }
  }

  function showPublish() {
    if (!canPublishGithub) return
    publishName = repoName.replace(/[^a-z\d_.-]/gi, '-').slice(0, 100)
    publishPrivate = true
    publishError = ''
    publishCreated = ''
    publishOpen = true
    void refreshGithub(true)
  }

  function executeHistorySync() {
    if (historySyncReason) return
    if (githubPublish) showPublish()
    else if (historySync) void sync(historySync)
  }

  async function publish() {
    const login = github?.account?.login
    const branch = snapshot?.branch
    const head = snapshot?.head
    if (!communication || busy || staging || !branch || !head || !login || !publishNameValid
      || snapshot?.remotes.length && !publishResuming) return
    const target = login + '/' + publishName.trim()
    let failed = false
    busy = true
    pushing = true
    publishError = ''
    actionLabel = 'GitHub への公開'
    log(actionLabel + ' を開始')
    try {
      const url = await api.publishGithub(publishName.trim(), login, publishPrivate, { branch, head })
      log(url + ' に Push しました')
      publishOpen = false
    } catch (error) {
      failed = true
      publishError = String(error)
      log(publishError, true)
    } finally {
      await refresh()
      if (failed && snapshot?.remotes.length) publishCreated = target
      pushing = false
      busy = false
      actionLabel = ''
    }
  }

  function graphReady(root: string) {
    if (root !== snapshot?.root) return
    pageReady('Graph', root)
    if (benchmark === 'graph' && !graphMeasured) {
      graphMeasured = true
      requestAnimationFrame(() => void api.benchmarkReady('graph'))
    }
  }

  function showGraph(oid?: string) {
    locate = oid ? { kind: 'commit', oid, stamp: ++stamp } : { kind: 'head', stamp: ++stamp }
    selectPage('Graph')
  }

  function shortcuts(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || document.querySelector('dialog[open]')) return
    if (shownPage === page && executeShortcut.matches(event)) {
      if (page === 'Changes') {
        event.preventDefault()
        if (!event.repeat) changesPanel?.executePrimary()
      } else if (page === 'History' && !document.querySelector('[role=menu]:not([inert])')) {
        event.preventDefault()
        if (!event.repeat) executeHistorySync()
      }
      return
    }
    if (!(event.metaKey || event.ctrlKey) || event.altKey) return
    const tab = pages[Number(event.key) - 1]
    if (tab && snapshot) { event.preventDefault(); selectTab(tab) }
  }
</script>

<svelte:window onkeydown={shortcuts} oncontextmenu={event => event.preventDefault()} />

<div class="app" use:horizontalTabSwipe={{ enabled: () => !!snapshot, navigate: swipePage }}>
  <header class="topbar" class:mac data-tauri-drag-region>
    {#if snapshot}
      <nav aria-label="リポジトリの画面" transition:fadeView>
        {#each pages as tab, index}
          {@const shortcut = commandShortcut(String(index + 1))}
          {@const count = tab === 'Changes' ? snapshot.changes.length : tab === 'History' ? unpushedCount : otherUnpushedCount}
          {@const countLabel = tab === 'Changes' ? ' 件の変更' : tab === 'History'
            ? ' 件のリモート未反映コミット' : ' 件の他ブランチのリモート未反映コミット'}
          <button class:active={page === tab} aria-current={shownPage === tab ? 'page' : undefined}
            aria-keyshortcuts={shortcut.aria} onclick={() => selectTab(tab)}>
            {tab}
            <kbd class="shortcut" aria-hidden="true">{shortcut.label}</kbd>
            <span class="tab-badge" class:no-count={!count} aria-hidden={!count} aria-label={count + countLabel}>
              {count > 999 ? '999+' : count}
            </span>
          </button>
        {/each}
      </nav>
      <div class="spacer" data-tauri-drag-region></div>
      <div class="workspace-controls" transition:fadeView>
        <RepositoryButton root={repoRoot} current={snapshot.root} disabled={reasonOf(busy && reasons.busy, staging && reasons.staging)}
          onclick={() => workspace('open')} onopen={openRecentWorkspace} {report} />
        <WorktreeMenu {snapshot} {busy} onopen={openWorktree} {report} />
        <button type="button" class="header-value quiet" data-tooltip={snapshot.branch ?? snapshot.head ?? branchName}
          aria-label={branchName + ' · グラフで表示'} onclick={() => showGraph()}>
          <Icon name="branch" size={14} /><span class="truncate">{branchName}</span>
        </button>
      </div>
      <div class="sync" transition:fadeView>
        <SyncButton kind="fetch" label="Fetch" disabled={reasonOf(!communication && reasons.offline, busy && reasons.busy, !snapshot.remotes.length && reasons.noRemote)}
          progress={activeSync?.kind === 'fetch' ? activeSync.progress : undefined} onclick={() => run({ kind: 'fetch' })} />
      </div>
    {:else}
      <div class="spacer" data-tauri-drag-region></div>
    {/if}
    <button type="button" class="icon quiet" aria-label="GitHub アカウント" data-tooltip={github?.account?.login ?? 'GitHub アカウント'} onclick={showGithub}>
      {#if github?.account}<Avatar name={github.account.login} size={22} online={communication} profile={github.account.avatar} />
      {:else}<Icon name="user" size={16} />{/if}
    </button>
    <button class="icon quiet log-trigger" class:working={busy} aria-label="Git 操作ログ"
      data-tooltip={busy ? actionLabel + ' を実行中' : snapshot?.operation ? snapshot.operation + ' を処理中' : 'Git 操作ログ'} onclick={openLog}>
      <Icon name={snapshot?.operation ? 'merge' : 'terminal'} size={16} />{#if busy || failureUnread}<span aria-hidden="true" transition:fadeView></span>{/if}
    </button>
  </header>

  {#if guidance}
    <div class="operation-guidance" role="status" transition:slideView><span>{guidance.reason} {guidance.paths.join('、')}{guidance.target ?? ''}</span>
      {#if guidance.target}
        <button onclick={() => guidance?.target && (guidance.family ? switchFamily(guidance.target) : openWorktree(guidance.target, true))}>
          {guidance.family ? '子を開く' : 'ワークツリーを開く'}
        </button>
      {/if}
      <button class="quiet" onclick={() => guidance = null} aria-label="案内を閉じる">閉じる</button>
    </div>
  {/if}
  <div class="workspace-body">
  <main aria-busy={page !== shownPage || initial}>
    {#if snapshot}
      {#key snapshot.repository}
      <div class="workspace-view workspace-pages" data-slide={slideDirection || undefined} transition:fadeView|global>
      <div class="page" class:active-page={shownPage === 'Changes'} class:requested-page={page === 'Changes'} class:leaving-page={leavingPage === 'Changes'} inert={shownPage !== 'Changes'}>
        {#key snapshot.root}
          <Changes bind:this={changesPanel} {snapshot} {revision} {conflictRequest} visible={page === 'Changes'} bind:draft {busy} {staging} {run} {report} {copyText} {continueOperation} {continueLabel} {editedResolutions}
            checkoutSelections={selections(snapshot.root)} addSubmodule={() => snapshot && modules?.add(snapshot.root)}
            inspectSubmodule={path => modules?.inspect(path)} openSubmodule={switchFamily} {useSubmoduleCheckout} />
        {/key}
      </div>
      <div class="page history-page" class:active-page={shownPage === 'History'} class:requested-page={page === 'History'} class:leaving-page={leavingPage === 'History'}
        class:show-sync={historySync !== null || githubPublish} inert={shownPage !== 'History'}>
        {#key JSON.stringify([historySearch.kind, historySearch.query])}
        <Timeline {pushing} {pulledHistory} {aiOids} {communication} visible={page === 'History'} search={historySearch} onsearch={openSearch}
          onsearchpath={showFileHistory}
          onclearsearch={() => setHistorySearch({ ...historySearch, query: '' })} {snapshot} {draft} {busy} {run} {report} {copyText} onlocate={showGraph} onready={root => pageReady('History', root)} />
        {/key}
        {#if githubPublish || historySync}
          {@const kind = githubPublish ? 'push' : historySync ?? 'push'}
          <div class="history-sync" transition:fadeView>
            {#if kind === 'push' && !local?.upstream && snapshot.remotes.length > 1}
              <div inert={busy || staging}>
                <SelectMenu label="リモート" bind:value={() => selectedRemote, value => remote = value}
                  options={snapshot.remotes.map(name => ({ value: name, label: name }))} />
              </div>
            {/if}
            <SyncButton {kind} label={githubPublish ? 'Publish' : kind === 'pull' ? 'Pull' : local?.upstream ? 'Push' : 'Publish'}
              count={githubPublish ? 0 : (kind === 'pull' ? snapshot.behind : snapshot.ahead) ?? 0}
              title={githubPublish ? snapshot.head ? 'GitHub に公開' : '最初のコミットを作成してください' : remoteLabel} disabled={historySyncReason}
              progress={githubPublish ? publishOpen && busy ? null : undefined : activeSync?.kind === kind ? activeSync.progress : undefined}
              showShortcut onclick={executeHistorySync} />
          </div>
        {/if}
      </div>
      <div class="page" class:active-page={shownPage === 'Graph'} class:requested-page={page === 'Graph'} class:leaving-page={leavingPage === 'Graph'} inert={shownPage !== 'Graph'}>
        <Graph visible={page === 'Graph'} {communication} {snapshot} {worktreeRevision} {draft} {busy} {run} {report} {openWorktree}
          locate={shownPage === 'Graph' ? locate : null} {showWorktreeChanges} onsearchpath={showFileHistory} {copyText} onready={graphReady} />
      </div>
      </div>
      {/key}
    {:else if initial}
      <div class="workspace-view loading-region" transition:fadeView><LoadingSpinner pending={initial} label="リポジトリを確認中" /></div>
    {:else}
      <div class="workspace-view" transition:fadeView>
      <section class="welcome" aria-labelledby="welcome-title">
        <div class="welcome-heading">
          <h1 id="welcome-title">{recent.length ? '最近開いたワークツリー' : 'リポジトリを開く'}</h1>
          <button class="primary" {...unavailable(busy && reasons.busy)} aria-keyshortcuts={commandShortcut('O').aria} onclick={() => workspace('open')}>
            <Icon name="folder" />フォルダから開く<kbd class="shortcut" aria-hidden="true">{commandShortcut('O').label}</kbd>
          </button>
        </div>
        {#if recent.length}
          <RecentWorktrees paths={recent} disabled={reasonOf(busy && reasons.busy, staging && reasons.staging)} onopen={openRecentWorkspace} />
        {/if}
      </section>
      </div>
    {/if}
    <LoadingSpinner pending={page !== shownPage} label="画面を読み込み中" />
  </main>
    <SubmoduleControls bind:this={modules} root={snapshot?.root ?? ''} revision={revision + submoduleRevision}
      busy={busy || staging} {communication} switchTo={switchFamily} run={runSubmodule} savedPlan={savedSubmodulePlan} {report} />
  </div>
  <div class="copy-status" role="status">{#if toast}{#key toast}<span transition:fadeView|global><Icon name="check" />{toast}</span>{/key}{/if}</div>
</div>

{#if workspaceOpen}
  <Modal title={mode === 'clone' ? 'リポジトリを Clone' : mode === 'init' ? 'リポジトリを初期化' : 'リポジトリを開く'}
    icon={mode === 'clone' ? 'pull' : 'folder'} onclose={() => { if (!busy) workspaceOpen = false }}>
    <form class="dialog-content" onsubmit={event => { event.preventDefault(); void openWorkspace(path.trim(), mode, url) }}>
      {#if mode === 'clone'}
        <label for="clone-url">リポジトリ URL</label><input {...textInputAttributes} id="clone-url" placeholder="https://github.com/owner/repository.git" bind:value={url} />
      {/if}
      <label for="workspace-path">{mode === 'clone' ? 'Clone 先のパス' : 'フォルダのパス'}</label>
      <div class="path-entry"><input {...textInputAttributes} id="workspace-path" class="grow" bind:value={path} /><button type="button" {...unavailable(busy && reasons.busy, picking && reasons.picking)} onclick={browseWorkspace}><Icon name="folder" />参照</button></div>
      {#if mode === 'clone'}
        <label class="clone-submodules"><input type="checkbox" bind:checked={cloneSubmodules} {...unavailable(busy && reasons.busy)} />サブモジュールも取得</label>
      {/if}
      {#if mode === 'open' && recent.length}
        <section class="workspace-recent" aria-labelledby="workspace-recent-title">
          <h3 id="workspace-recent-title">最近開いたワークツリー</h3>
          <RecentWorktrees paths={recent} disabled={reasonOf(busy && reasons.busy, staging && reasons.staging, picking && reasons.picking)} onopen={openRecentWorkspace} />
        </section>
      {/if}
      <div class="dialog-buttons">
        <button type="button" class="quiet" {...unavailable(busy && reasons.busy)} onclick={() => workspaceOpen = false}>キャンセル</button>
        <button class="primary" class:tone-add={mode !== 'open'} {...unavailable(busy && reasons.busy, mode === 'clone' && !url.trim() && reasons.required('リポジトリ URL'),
          !path.trim() && reasons.required(mode === 'clone' ? 'Clone 先のパス' : 'フォルダのパス'), mode === 'clone' && !communication && reasons.offline)}>{mode === 'clone' ? 'Clone' : mode === 'init' ? 'Init' : '開く'}</button>
      </div>
    </form>
  </Modal>
{/if}

{#if $commitDialog}
  {#key $commitDialog}<CommitDialog request={$commitDialog} {communication} />{/key}
{/if}

{#if githubOpen}
  <GithubDialog status={github} checking={githubChecking} checkError={githubError} {communication}
    refresh={() => refreshGithub(true)} close={() => githubOpen = false} />
{/if}

{#if publishOpen && !githubOpen}
  <Modal title="GitHub に公開" subtitle={branchName + ' のコミットを Push します'} icon="push"
    onclose={() => { if (!busy) publishOpen = false }}>
    <form class="dialog-content" onsubmit={event => { event.preventDefault(); void publish() }}>
      <div class="publish-account loading-region">
        <LoadingSpinner pending={githubChecking} label="GitHub アカウントを確認中" />
        {#if github?.account}<p>公開先 <strong>{github.account.login}/{publishName.trim()}</strong></p>
        {:else if !githubChecking}
          <p>{github?.guidance ?? githubError}</p>
          <button type="button" class="quiet" onclick={showGithub}><Icon name="user" />GitHub アカウント</button>
        {/if}
      </div>
      <label for="publish-name">リポジトリ名</label>
      <input {...textInputAttributes} id="publish-name" bind:value={publishName} maxlength="100" required
        {...unavailable(busy && reasons.busy, publishResuming && '作成済みのリポジトリへ Push します')} />
      <label class="publish-visibility"><input type="checkbox" bind:checked={publishPrivate}
        {...unavailable(busy && reasons.busy, publishResuming && '作成済みのリポジトリへ Push します')} />非公開リポジトリ</label>
      {#if !publishPrivate}<p class="tone-change" transition:slideView>公開リポジトリは誰でも閲覧できます</p>{/if}
      {#if publishError || githubError}<p class="publish-error tone-remove copyable" role="alert" transition:slideView>{publishError || githubError}</p>{/if}
      <div class="dialog-buttons">
        {#if busy && pushing}
          <button type="button" class="quiet" onclick={() => api.cancel().catch(report)}>キャンセル</button>
        {:else}
          <button type="button" class="quiet" {...unavailable(busy && reasons.busy)} onclick={() => publishOpen = false}>{snapshot?.remotes.length ? '閉じる' : 'キャンセル'}</button>
        {/if}
        <button class="primary" {...unavailable(!!snapshot?.remotes.length && !publishResuming && 'すでにリモートが登録されています', !communication && reasons.offline, busy && reasons.busy,
          githubChecking && 'GitHub アカウントを確認中です', !github?.account && 'GitHub アカウントにサインインしてください',
          !publishName.trim() ? reasons.required('リポジトリ名') : !publishNameValid && 'リポジトリ名には英数字と . _ - だけを使えます')}>
          <LoadingSpinner pending={busy} label="GitHub に公開中" inline />{publishResuming ? 'Push を再試行' : '作成して Push'}
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if logOpen}
  <Modal title="Git 操作ログ" icon="terminal" wide onclose={closeLog}>
    <div class="dialog-content">
      {#if busy}<div class="log-active" transition:slideView><LoadingSpinner pending={busy} inline /><strong>{actionLabel} を実行中</strong><div class="spacer"></div>
        {#if activeSync || submoduleRunning}<button class="quiet" onclick={() => api.cancel().catch(report)}>キャンセル</button>{/if}</div>{/if}
      {#if snapshot?.operation}
        <div class="log-active operation-controls" transition:slideView><Icon name="merge" /><strong>{snapshot.operation} を処理中</strong><div class="spacer"></div>
          <button class="quiet" onclick={() => { closeLog(); selectPage('Changes') }}>Changes で確認</button>
          {#if canSkipOperation && !skipEmpty}
            <button class="quiet" {...unavailable(busy && reasons.busy, staging && reasons.staging)} onclick={() => finishOperation('skip')}>スキップ</button>
          {/if}
          {#if snapshot.operation !== 'stash'}
            <button class="quiet" {...unavailable(busy && reasons.busy, staging && reasons.staging)} onclick={() => finishOperation('quit')}>操作状態を終了</button>
          {/if}
          <button class="quiet" {...unavailable(busy && reasons.busy, staging && reasons.staging)} onclick={() => finishOperation('abort')}>中止</button>
          <button class="primary tone-change" {...unavailable(busy && reasons.busy, staging && reasons.staging, snapshot.changes.some(file => file.conflict) && reasons.conflicts)} onclick={continueOperation}>{continueLabel}</button>
        </div>
      {/if}
      <div class="log-list" role="log">
        {#each logs as entry (entry.id)}
          <div class:error={entry.error} transition:slideView><time>{entry.time}</time><pre class="copyable">{entry.text}</pre></div>
        {:else}<p transition:slideView>操作履歴はありません</p>{/each}
      </div>
    </div>
  </Modal>
{/if}

{#if branchCommitResult && !busy && !$commitDialog && snapshot?.root === branchCommitResult.root}
  {@const result = branchCommitResult}
  {@const notice = result.notice ?? (snapshot.changes.length
    ? `「${result.name}」にコミットしました\n残りの変更は現在の Changes で編集できます` : null)}
  <Modal title="新規ブランチにコミット" icon="branch" onclose={() => branchCommitResult = null}>
    <div class="dialog-content">
      <p class="dialog-message">{notice ?? `「${result.name}」にコミットしました\n新しいブランチに移動しますか？`}</p>
      <div class="dialog-buttons">
        {#if notice}
          <button class="primary" onclick={() => branchCommitResult = null}>閉じる</button>
        {:else}
          <button class="quiet" onclick={() => branchCommitResult = null}>とどまる</button>
          <button class="primary" onclick={moveAfterBranchCommit}>移動する</button>
        {/if}
      </div>
    </div>
  </Modal>
{/if}
<Dialogs />
{#if communication && aiPrompt}
  {#key [aiPrompt.id, aiPrompt.prompt.kind].join(':')}
    <AiPrompt job={aiPrompt} />
  {/key}
{/if}

<style>
  .tab-badge { flex: 0 0 29px; width: 29px; padding: 1px 0; border-radius: 10px; background: #333; color: var(--text); font-size: 10px; font-variant-numeric: tabular-nums; text-align: center; transition: opacity .15s; }
  .tab-badge.no-count { opacity: 0; }
  nav button { justify-content: center; }
  nav button:nth-child(-n+2) { min-width: 96px; }
  .history-page { --sync-inset: 18px; --sync-height: 44px; }
  .history-page.show-sync { --history-list-bottom-space: calc(var(--sync-height) + 2 * var(--sync-inset)); }
  .history-sync {
    position: absolute; left: var(--sync-inset); bottom: var(--sync-inset); z-index: 3;
    display: flex; align-items: center; gap: 8px;
  }
  .copy-status { display: grid; position: fixed; z-index: 20; bottom: 18px; left: 50%; transform: translateX(-50%); pointer-events: none; }
  .copy-status span { grid-area: 1 / 1; display: flex; align-items: center; gap: 8px; padding: 9px 13px; border-radius: 5px; background: #252525; box-shadow: 0 0 0 1px #494949, 0 3px 15px #000a; }
  .publish-account { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 32px; }
  .publish-account p { margin: 0; overflow-wrap: anywhere; }
  .publish-visibility { display: flex; align-items: center; gap: 7px; }
  .publish-error { white-space: pre-wrap; overflow-wrap: anywhere; }
  .welcome { width: min(620px, 100%); height: 100%; margin: auto; padding: 48px 24px 24px; display: flex; flex-direction: column; gap: 14px; }
  .welcome-heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .welcome-heading h1 { margin: 0; font-size: 17px; }
  .workspace-recent { --recent-list-max-height: min(284px, 43vh); margin-top: 6px; }
  .workspace-recent h3 { margin: 0 0 6px; font-size: 11px; color: #cdcdcd; }
</style>
