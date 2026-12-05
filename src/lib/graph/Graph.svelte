<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte'
  import { crossfade } from 'svelte/transition'
  import * as api from '../api'
  import { openHarness } from '../ai/api'
  import { openWorktree as openInIde } from '../ide/api'
  import type { Branch, BranchDeletionPreview, Draft, EditBranchAction, GraphLabel, MergeMethod, RunAction, Selection, Snapshot } from '../api'
  import { createHistoryEdits, type HistoryContext } from '../history/historyEdits.svelte'
  import { remoteTipKey } from '../repositoryRefs'
  import { branchNodeKey, checkoutNodeKey, graphColor, graphNodeHasKey, graphNodeKey, type GraphBounds, type GraphChanges, type GraphNode, type GraphRequest, type GraphResponse, type GraphView, type GraphViewAction } from './graph'
  import type { ExpandedFold } from './graphFolds'
  import { graphTransitionDuration, graphTransition, shiftGraphFrame, type GraphFrame } from './graphMotion'
  import GraphWorker from './graph.worker?worker'
  import { drawGraphEdges } from './drawGraphEdges'
  import { branchArrow, branchLabelPitch, graphOrigin, initialCamera, lanePitch, midpoint, revealOffset, zoomCamera, type Camera, type Point } from './graphViewport'
  import { askConfirm, askText } from '../ui/dialog'
  import type { CopyText } from '../clipboard'
  import { createPullRequestGraph } from '../github/pullRequestGraph.svelte'
  import { pullState, type PullGraphData, type PullRequest } from '../github/pullRequests'
  import PullRequestPanel from '../github/PullRequestPanel.svelte'
  import GraphOperationBar from './GraphOperationBar.svelte'
  import GraphJump from './GraphJump.svelte'
  import { extraWorktreeHeads, graphWorktrees, type GraphLocation, type GraphTarget, type GraphWorktree } from './graphTargets'
  import BranchEditDialog from './BranchEditDialog.svelte'
  import BranchInspector from './BranchInspector.svelte'
  import InspectorHeader from '../ui/InspectorHeader.svelte'
  import CommitInspector from '../commits/CommitInspector.svelte'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'
  import Avatar from '../ui/Avatar.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { worktreeRemovalBlocked, worktreeRemovalState } from '../worktrees/removeWorktree'
  import WorktreeForm from '../worktrees/WorktreeForm.svelte'
  import Modal from '../ui/Modal.svelte'
  import { fadeView, flyView, motionDuration, reducedMotion, scaleOverlay, slideView } from '../ui/motion'
  import { createContextMenu, isContextMenuKey } from '../ui/contextMenu.svelte'
  import MenuPanel, { type MenuItem } from '../ui/MenuPanel.svelte'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'

  let { visible, snapshot, worktreeRevision = 0, draft, communication, busy, run, report, locate, onready, openWorktree, showWorktreeChanges, onsearchpath, copyText }: {
    visible: boolean; snapshot: Snapshot; worktreeRevision?: number; draft: Draft; communication: boolean; busy: boolean; run: RunAction
    openWorktree: (path: string, newWindow: boolean) => Promise<boolean>
    showWorktreeChanges: (path: string) => void
    onsearchpath: (path: string) => void
    copyText: CopyText
    report: (error: unknown) => void; locate: GraphLocation | null; onready?: (root: string) => void
  } = $props()

  let editingBranch = $state.raw<Branch | null>(null)
  let branchRename: { from: string; to: string } | undefined
  let worktreeSource = $state.raw<Branch | null>(null)
  let camera = $state.raw<Camera>(initialCamera)
  let width = $state(0)
  let height = $state(0)
  let viewport = $state<HTMLDivElement>()
  let bottomControls = $state<HTMLDivElement>()
  let canvas = $state<HTMLCanvasElement>()
  let dimmedCanvas = $state<HTMLCanvasElement>()
  let glowCanvas = $state<HTMLCanvasElement>()
  let deletionCanvas = $state<HTMLCanvasElement>()
  let graph = $state.raw<GraphView>({ nodes: [], strokes: [] })
  let frame = $state.raw<GraphFrame>({ nodes: [], strokes: [] })
  let animationFrame = 0
  let hasLayout = false
  let transition: ReturnType<typeof graphTransition>
  let progress = 0
  let size = $state.raw<Point>({ x: 0, y: 0 })
  let layoutReady = $state(false)
  let awaitingLayoutView = $state(false)
  let placedGraph = false
  let empty = $state(false)
  let loading = $state(false)
  let switchingWorktree = $state(false)
  let labels = $state.raw(new Map<string, GraphLabel | null>())
  let loadingLabels = $state(false)
  let locating = $state(false)
  let inspector = $state(false)
  type SelectionOperation = { kind: 'compare' | 'merge'; source: Selection; target?: string; method?: MergeMethod }
  type SquashOperation = {
    kind: 'squash'; context: HistoryContext; remoteTips: string
    candidates: Map<string, number> | null; selected: ReadonlySet<string>; preparing: boolean
  }
  let operation = $state.raw<SelectionOperation | SquashOperation | null>(null)
  const selectionOperation = $derived(operation?.kind !== 'squash' ? operation : null)
  const squash = $derived(operation?.kind === 'squash' ? operation : null)
  const mergeSource = $derived(selectionOperation?.kind === 'merge' ? selectionOperation.source : null)
  const mergeMethod = $derived<MergeMethod>(selectionOperation?.method ?? 'merge')
  const openingPull = $derived(!!mergeSource && mergeMethod === 'pull_request')
  const remoteTips = $derived(remoteTipKey(snapshot.branches))
  const squashBlocked = $derived(snapshot.operation ? '進行中の操作を続行または中止してください'
    : snapshot.changes.length ? '未コミットの変更をコミットまたは Stash してください' : undefined)
  const squashReady = $derived.by(() => {
    if (!squash?.candidates || squash.selected.size < 2) return false
    let first = Infinity
    let last = -1
    for (const oid of squash.selected) {
      const index = squash.candidates.get(oid)!
      first = Math.min(first, index)
      last = Math.max(last, index)
    }
    return last - first + 1 === squash.selected.size
  })
  type PullTarget = { number: number; anchorKey: string } | { oid: string; details: boolean }
  type GraphSelection = { kind: 'nodes'; nodes: Selection[] } | { kind: 'worktree'; path: string } | { kind: 'pull'; target: PullTarget }
  let selection = $state.raw<GraphSelection | null>(null)
  const choice = $derived(selection?.kind === 'nodes' ? selection.nodes : [])
  const selectedWorktree = $derived(selection?.kind === 'worktree' ? selection.path : null)
  const pullPanel = $derived(selection?.kind === 'pull' ? selection.target : null)
  type MenuTarget = Selection | Extract<GraphTarget, { kind: 'worktree' }>
  const contextMenu = createContextMenu<MenuTarget>()
  const menu = $derived(contextMenu.current)
  const historyEdits = createHistoryEdits(() => ({ snapshot, draft, busy }),
    () => visible && menu && isUndoTarget(menu.item) ? snapshot.head : null, action => run(action), error => report(error))
  let deletion = $state.raw<{ id: number; branch: Branch; plan?: BranchDeletionPreview; ready?: boolean } | null>(null)
  let deletionCancel = $state<HTMLButtonElement>()
  let deletionId = 0
  let cameraFrame = 0
  let cameraCorrection = 0
  let parent = $state(0)
  let dragging = $state(false)
  let pointers = new Map<number, Point>()
  let press: Point | null = null
  let moved = false
  let gestureScale = 0
  let worker: Worker | undefined
  let viewId = 0
  let appliedView = 0
  let layoutView = 0
  let viewActionId = 0
  let expandedFolds = $state.raw<ExpandedFold[]>([])
  let bounds: (GraphBounds & { preview: number }) | undefined
  let seekId = 0
  type Seek = { id: number; key: string; select: boolean; target?: GraphTarget }
  let pendingSeek = $state.raw<Seek>()
  let arrived = $state.raw<Seek>()
  let handled = 0
  let fingerprint = ''
  let graphRoot = ''
  let measured = false
  const overview = $derived(camera.scale < .52)
  const conflicts = $derived(snapshot.changes.filter(file => file.conflict).length)
  const merging = $derived(snapshot.operation === 'merge')
  let scannedChanges = $state.raw<{ root: string; summaries: api.WorktreeChanges[] }>()
  const changesByPath = $derived.by(() => {
    const changes = new Map<string, api.WorktreeChanges>()
    const { root, head, branch, mergeHeads, worktrees } = snapshot
    if (snapshot.changes.length || merging) {
      changes.set(root, { path: root, head, branch, mergeHeads, count: snapshot.changes.length, conflicts, merging })
    }
    if (scannedChanges?.root === root) {
      const trees = new Map(worktrees.map(tree => [tree.path, tree]))
      for (const summary of scannedChanges.summaries) {
        const tree = trees.get(summary.path)
        if (summary.path !== root && tree && !tree.bare && !tree.prunable
          && tree.head === summary.head && tree.branch === summary.branch) {
          changes.set(summary.path, { ...summary, head: summary.head && !/^0+$/.test(summary.head) ? summary.head : null })
        }
      }
    }
    return changes
  })

  function changesTitle(path: string, changes?: api.WorktreeChanges) {
    const status = changes?.conflicts
      ? (changes.merging ? 'Merge · ' : '') + changes.conflicts + ' ファイル競合'
      : changes?.merging ? 'Merge · 続行待ち'
      : changes ? 'Changes (' + changes.count + ')' : 'Changes'
    return path === snapshot.root ? status : status + ' · ' + api.basename(path)
  }
  const deletingOids = $derived(new Set(deletion?.ready ? deletion.plan?.removed.filter(oid => !retainedByPull.has(oid)) : []))
  const single = $derived(choice.at(-1))
  const comparison = $derived(choice.length === 2 ? [choice[0], choice[1]] as [Selection, Selection] : null)
  const branches = $derived(new Map(snapshot.branches.map(branch => [branch.reference, branch])))
  const headKey = $derived(checkoutNodeKey(snapshot.branch, snapshot.head, branches))
  const worktrees = $derived(graphWorktrees(snapshot))
  const worktreesByPath = $derived(new Map(worktrees.map(tree => [tree.path, tree])))
  const inspectedWorktree = $derived(selectedWorktree ? worktreesByPath.get(selectedWorktree) : undefined)
  const worktreeHeads = $derived(extraWorktreeHeads(worktrees, snapshot))
  const mergeTarget = $derived(selectionOperation?.target ? branches.get(selectionOperation.target) : undefined)
  const candidates = $derived(mergeSource ? snapshot.branches.filter(branch => canMergeInto(branch)) : [])
  const selectedBranch = $derived(!comparison && single?.kind === 'branch' ? branches.get(single.reference) : undefined)
  const [sendRef, receiveRef] = crossfade({ duration: () => reducedMotion() ? 0 : 280 })
  let shownHead = $state.raw<string | null>(null)
  let worktreesAt = $state.raw(new Map<string, GraphWorktree[]>())

  const pulls = createPullRequestGraph()
  let sentPulls = $state.raw<PullGraphData>()
  const retainedByPull = $derived(new Set(sentPulls?.commits.map(commit => commit.oid)))
  let pullContext = ''
  const selectedNumber = $derived(pullPanel && 'number' in pullPanel ? pullPanel.number : undefined)
  const githubCommunication = $derived(snapshot.remotes.length ? communication : undefined)
  const selectedPull = $derived(pulls.requests.find(pull => pull.summary.number === selectedNumber))
  const panelOid = $derived(pullPanel && 'oid' in pullPanel ? pullPanel.oid : undefined)
  const anchorKey = $derived.by(() => {
    if (deletion || operation) return null
    if (pullPanel && 'number' in pullPanel) return pullPanel.anchorKey
    if (pullPanel) return (pullPanel.details ? 'commit:' : 'mail:') + pullPanel.oid
    if (inspectedWorktree) return worktreeAnchor(inspectedWorktree)
    if (!single) return null
    return single.kind === 'commit' ? 'commit:' + single.oid : 'branch:' + single.reference
  })

  const panelTarget = $derived(inspector || pullPanel ? anchorKey : null)
  const selectedTitle = $derived(panelTarget?.startsWith('commit:') ? labels.get(panelTarget.slice(7))?.title : undefined)
  const detailWidth = $derived(width * .55)
  let expanded = $state(false)
  $effect.pre(() => { if (!panelTarget) expanded = false })
  const panelWidth = $derived(expanded ? detailWidth : Math.min(320, detailWidth))

  // Wait for a located node to enter the virtualized view before measuring its rendered label.
  $effect(() => {
    if (!visible || pendingSeek || !panelTarget || !viewport || !width || !height) return
    const key = panelTarget
    // Re-selecting the same item after a manual pan must also reveal it.
    if (!pullPanel) void choice
    // Labels are loaded asynchronously and can change the measured width.
    void selectedTitle
    const rect = anchorRect(key)
    if (!rect) {
      void graph
      return
    }
    untrack(() => {
      const shift = revealOffset(rect.left, rect.width, 16, width - panelWidth - 16)
      const current = camera
      if (shift) moveCamera({ ...current, x: current.x + shift }, 200)
    })
  })

  function closePanel() {
    inspector = false
    if (selection?.kind === 'pull') selection = null
    cancelAnimationFrame(cameraFrame)
    viewport?.focus({ preventScroll: true })
  }

  const conversationPulls = $derived.by(() => {
    if (selectedPull) return [selectedPull]
    if (!pullPanel || !('oid' in pullPanel) || pullPanel.details) return []
    const oid = pullPanel.oid
    return pulls.requests.filter(pull => pull.anchor === oid || pull.target === oid
      || pull.commits.some(commit => commit.oid === oid))
  })
  const failedConversation = $derived(conversationPulls.find(pull => pulls.errors.has(pull.summary.number)))
  const highlighted = $derived(new Set(selectedPull ? [
    ...selectedPull.commits.map(commit => commit.oid), selectedPull.anchor, selectedPull.target,
  ] : []))
  const pullsAt = $derived.by(() => {
    const map = new Map<string, PullRequest[]>()
    for (const pull of pulls.requests) {
      for (const oid of new Set([pull.anchor, pull.target])) {
        if (oid) map.set(oid, [...(map.get(oid) ?? []), pull])
      }
    }
    return map
  })

  $effect(() => {
    const context = JSON.stringify([snapshot.repository, snapshot.remotes, communication])
    if (context !== pullContext) {
      pullContext = context
      pulls.clear(snapshot.root)
      untrack(() => { if (selection?.kind === 'pull') selection = null })
    }
  })

  $effect(() => {
    const data = pulls.data
    if (!layoutReady || !visible || deletion || sentPulls === data) return
    if (sentPulls || data.commits.length || data.anchors.length) send({ kind: 'pulls', data })
    sentPulls = data
  })

  $effect(() => {
    if (!visible || !communication || pulls.loading || pulls.reading !== null) return
    const pull = conversationPulls.find(item => !pulls.hasConversation(item) && !pulls.errors.has(item.summary.number))
    if (pull) untrack(() => { void pulls.read(pull,
      () => visible && communication && conversationPulls.some(item => item.summary.number === pull.summary.number)) })
  })

  function openPull(number: number, oid?: string) {
    if (deletion || operation) return
    const anchorKey = oid ? 'pull:' + number + ':' + oid : panelTarget
    if (!anchorKey) return
    selectPullTarget({ number, anchorKey })
  }

  function selectPullTarget(target: PullTarget) {
    cancelSeek()
    inspector = false
    selection = { kind: 'pull', target }
  }

  onDestroy(() => {
    const instance = worker
    worker = undefined
    instance?.terminate()
    cancelAnimationFrame(animationFrame)
    pulls.clear()
    cancelAnimationFrame(cameraFrame)
  })

  // Rescan other worktrees when their list, heads or Git data change, or when the window regains
  // focus after edits elsewhere (their working files are not watched), not on every refresh here.
  let worktreeScan = $state(0)
  $effect(() => {
    const rescan = () => { if (!document.hidden) worktreeScan++ }
    window.addEventListener('focus', rescan)
    document.addEventListener('visibilitychange', rescan)
    return () => {
      window.removeEventListener('focus', rescan)
      document.removeEventListener('visibilitychange', rescan)
    }
  })
  const otherWorktrees = $derived(JSON.stringify([snapshot.root, snapshot.worktrees
    .filter(tree => tree.path !== snapshot.root && !tree.bare && !tree.prunable)
    .map(tree => [tree.path, tree.head, tree.branch])]))
  $effect(() => {
    if (!visible) return
    void worktreeScan
    void worktreeRevision
    const [root, trees] = JSON.parse(otherWorktrees) as [string, unknown[]]
    if (!trees.length) return
    let active = true
    void api.otherWorktreeChanges(root).then(summaries => {
      if (active) scannedChanges = { root, summaries }
    }).catch(error => { if (active) console.error(error) })
    return () => { active = false }
  })
  $effect(() => {
    if (!visible) return
    const current = snapshot
    const extraHeads = worktreeHeads
    const changes = Array.from(changesByPath.values(), ({ path, branch, head, mergeHeads }) => ({ path, branch, head, mergeHeads }))
    const updated = JSON.stringify([current.root, current.branch, current.head, current.defaultBranchTips,
      current.branches.map(branch => [branch.reference, branch.oid, branch.upstream]), extraHeads, changes,
      worktrees.map(tree => [tree.path, tree.branch, tree.head])])
    if (updated !== fingerprint) {
      fingerprint = updated
      untrack(() => reset(current, changes, extraHeads))
    }
  })
  $effect(() => {
    if (!visible) untrack(() => { cancelSeek(); finishTransition(); closeDeletion(); operation = null; contextMenu.close(); worktreeSource = null; editingBranch = null })
  })
  $effect(() => {
    if (squash && (!historyEdits.matches(squash.context) || squash.remoteTips !== remoteTips || squashBlocked)) {
      operation = null
    }
  })
  $effect(() => {
    const request = locate
    if (!visible || !request || request.stamp === handled) return
    handled = request.stamp
    untrack(() => {
      if (request.kind === 'commit') seek(request.oid, true)
      else {
        operation = null
        closeDeletion()
        const reference = snapshot.branch
        if (reference && branches.has(reference)) jump({ kind: 'branch', reference })
        else if (headKey) seek(headKey)
      }
    })
  })
  $effect(() => {
    if (selectedWorktree !== null && !inspectedWorktree) {
      selection = null
      inspector = false
    }
    const request = pendingSeek
    if (!request?.target) return
    const key = targetKey(request.target)
    if (key !== request.key) untrack(() => {
      if (key) seek(key, false, request.target)
      else missingTarget()
    })
  })
  $effect(() => {
    const request = arrived
    if (!visible || loading || !request?.target || request.id !== pendingSeek?.id) return
    if (!frame.nodes.some(node => graphNodeHasKey(node, request.key) && !node.leaving && node.opacity !== 0)) return
    const target = request.target
    untrack(() => {
      finishSeek()
      if (target.kind === 'branch') choose(target, false, inspector || !!pullPanel)
      else selectWorktree(target.path)
      void tick().then(() => focusTarget(target, request.id))
    })
  })
  $effect(() => {
    if (!visible || !layoutReady || !width || !height) return
    if (awaitingLayoutView) untrack(() => {
      if (!placedGraph) {
        // Balance the margins around the lanes and their labels in the first view.
        camera = { ...camera, x: Math.max(0, (width - size.x - graphOrigin.x) / 2) }
        placedGraph = true
      }
      layoutView = requestGraphView()
      awaitingLayoutView = false
      resumeGraphActions()
    })
    else if (!empty || loading) updateGraphView()
  })
  $effect(() => {
    if (!visible || !layoutReady || loading || deletion || pendingSeek || !expandedFolds.length || !width || !height) return
    const { x, y, scale } = camera
    const current = { left: -x / scale, top: -y / scale, right: (width - x) / scale, bottom: (height - y) / scale }
    const side = width * .75 / scale
    const vertical = height * .75 / scale
    const close = expandedFolds.filter(fold => fold.x + lanePitch < current.left - side || fold.x > current.right + side
      || fold.bottom < current.top - vertical || fold.top > current.bottom + vertical).map(fold => fold.id)
    if (!close.length) return
    const timer = setTimeout(() => {
      if (!viewActionId) layoutView = requestGraphView({ closeFolds: close, anchorY: (current.top + current.bottom) / 2 })
    }, 250)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    if (!visible || !layoutReady || loadingLabels) return
    const oids = graph.nodes.flatMap(({ oid, githubOnly }) => oid && !githubOnly && !labels.has(oid) ? [oid] : []).slice(0, 180)
    if (oids.length) untrack(() => { void loadLabels(oids) })
  })
  function send(message: GraphRequest) { worker?.postMessage(message) }

  function resumeGraphActions() {
    if (pendingSeek) send({ kind: 'locate', id: pendingSeek.id, key: pendingSeek.key })
    if (deletion?.plan) sendDeletion(deletion.id, deletion.branch.reference, deletion.plan)
  }

  function updateGraphView() {
    const { x, y, scale } = camera
    const preview = deletion?.ready ? deletion.id : 0
    if (viewActionId || bounds?.preview === preview && -x / scale >= bounds.left && -y / scale >= bounds.top
      && (width - x) / scale <= bounds.right && (height - y) / scale <= bounds.bottom) return
    requestGraphView()
  }

  function requestGraphView(action?: GraphViewAction) {
    const { x, y, scale } = camera
    bounds = { left: (-x - width * .5) / scale, top: (-y - height * .6) / scale,
      right: (width * 1.5 - x) / scale, bottom: (height * 1.6 - y) / scale,
      preview: deletion?.ready ? deletion.id : 0 }
    const id = ++viewId
    if (action) viewActionId = id
    send({ kind: 'view', id, bounds, action })
    return id
  }

  function expandFold(id: string) {
    if (viewActionId || !layoutReady) return
    cancelSeek()
    viewport?.focus({ preventScroll: true })
    layoutView = requestGraphView({ openFold: id })
  }

  function finishTransition() {
    cancelAnimationFrame(animationFrame)
    transition = undefined
    frame = graph
  }

  function applyGraph(view: GraphView, layout: boolean, current: Snapshot, animate = true, pushedNodes?: ReadonlyMap<string, number>) {
    graph = view
    if (!layout) {
      frame = transition?.(view, progress) ?? view
      return
    }
    const refs = new Map(current.branches.map(branch => [branch.reference, branch]))
    shownHead = checkoutNodeKey(current.branch, current.head, refs)
    const grouped = new Map<string, GraphWorktree[]>()
    for (const tree of graphWorktrees(current)) {
      const reference = tree.path === current.root ? current.branch : tree.branch
      const key = checkoutNodeKey(reference, tree.head, refs)!
      const group = grouped.get(key) ?? []
      group.push(tree)
      grouped.set(key, group)
    }
    worktreesAt = grouped
    cancelAnimationFrame(animationFrame)
    transition = animate && hasLayout && visible && !reducedMotion() ? graphTransition(frame, view, pushedNodes) : undefined
    hasLayout = true
    if (!transition) {
      frame = view
      return
    }
    const start = performance.now()
    function advance(now: number) {
      progress = Math.min(1, (now - start) / graphTransitionDuration)
      if (progress === 1) finishTransition()
      else {
        frame = transition!(graph, progress)
        animationFrame = requestAnimationFrame(advance)
      }
    }
    advance(start)
  }

  function reset(current: Snapshot, changes: GraphChanges[], extraHeads: string[]) {
    const switchedWorktree = !!graphRoot && graphRoot !== current.root
    const openedFolds = switchedWorktree ? [] : expandedFolds.map(fold => fold.id)
    graphRoot = current.root
    switchingWorktree = switchedWorktree
    closeDeletion()
    if (switchedWorktree) {
      cancelSeek()
      cancelAnimationFrame(cameraFrame)
      finishTransition()
      contextMenu.close()
      worktreeSource = null
      editingBranch = null
      branchRename = undefined
    }
    if (pendingSeek) {
      cancelAnimationFrame(cameraFrame)
      arrived = undefined
    }
    worker?.terminate()
    sentPulls = undefined
    bounds = undefined
    layoutView = 0
    viewActionId = 0
    expandedFolds = []
    layoutReady = false
    awaitingLayoutView = false
    loading = true
    loadingLabels = false
    if (switchedWorktree || !squash) operation = null
    const rename = branchRename
    const renamed = rename && !branches.has(rename.from) && branches.has(rename.to)
    if (renamed) branchRename = undefined
    if (selection?.kind === 'nodes') {
      const nodes = renamed ? choice.map(node => node.kind === 'branch' && node.reference === rename.from
        ? { ...node, reference: rename.to } : node) : choice
      const remaining = nodes.filter(node => node.kind === 'commit' || branches.has(node.reference))
      if (nodes !== choice || remaining.length !== choice.length) setNodes(remaining)
      if (!remaining.length) inspector = false
    } else if (selectedWorktree && !worktreesByPath.has(selectedWorktree)) {
      selection = null
      inspector = false
    }
    let firstView = true
    const instance = new GraphWorker()
    worker = instance
    instance.onmessage = ({ data }: MessageEvent<GraphResponse>) => {
      if (worker !== instance) return
      if (data.kind === 'ready') {
        bounds = undefined
        size = data.size
        layoutReady = true
        awaitingLayoutView = !data.empty
        if (data.empty) {
          empty = true
          loading = false
          expandedFolds = []
          applyGraph({ nodes: [], strokes: [] }, true, current)
          firstView = false
          markReady()
          resumeGraphActions()
        }
      } else if (data.kind === 'view') {
        const actionReply = data.id === viewActionId
        if (actionReply) viewActionId = 0
        if (data.shiftY) {
          cameraCorrection += data.shiftY
          camera = { ...camera, y: camera.y - data.shiftY * camera.scale }
          if (bounds && data.id === viewId) {
            bounds.top += data.shiftY
            bounds.bottom += data.shiftY
          } else bounds = undefined
          frame = shiftGraphFrame(frame, data.shiftY)
        }
        if (data.id <= appliedView || (layoutView && data.id < layoutView)) {
          if (actionReply) updateGraphView()
          return
        }
        appliedView = data.id
        size = data.size
        expandedFolds = data.expandedFolds
        empty = false
        loading = false
        applyGraph(data.view, layoutView !== 0, current, !firstView || !switchedWorktree, data.pushedNodes)
        firstView = false
        layoutView = 0
        if (actionReply) updateGraphView()
        if (!data.view.nodes.length || data.view.nodes.some(node => node.oid === null ? !current.head : node.githubOnly || labels.has(node.oid))) markReady()
      } else if (data.kind === 'deletion') {
        if (deletion?.id !== data.id) return
        if (!data.bounds) {
          closeDeletion()
          report('グラフにブランチの先端が見つかりません\n対象を確認し直してください')
          return
        }
        deletion = { ...deletion, ready: true }
        layoutView = requestGraphView()
        focusDeletion(data.bounds)
      } else if (data.kind === 'locate') {
        if (data.expanded) layoutView = requestGraphView()
        const pending = pendingSeek
        if (data.id !== pending?.id) return
        if (!visible || !data.point) {
          if (visible && pending.target) missingTarget()
          else finishSeek()
          return
        }
        if (pending.target) {
          focusNode(data.point, () => { if (pendingSeek?.id === pending.id) arrived = pending })
          return
        }
        finishSeek()
        if (pending.select) {
          operation = null
          focusNode(data.point, () => { if (pending.id === seekId) choose({ kind: 'commit', oid: pending.key }) })
        } else focusNode(data.point)
      }
    }
    const failed = (error: unknown) => {
      if (worker !== instance) return
      loading = false
      cancelSeek()
      closeDeletion()
      report(error)
      markReady()
    }
    instance.onerror = () => failed('コミットグラフを読み込めませんでした')
    const graphBranches = current.branches.map(({ reference, name, oid, remote, upstream }) => ({ reference, name, oid, remote, upstream }))
    const tips = Array.from(new Set([
      ...(current.head ? [current.head] : []),
      ...graphBranches.map(branch => branch.oid), ...extraHeads,
      ...changes.flatMap(change => change.mergeHeads),
    ]))
    void api.graphTopology(tips).then(data => {
      if (worker !== instance) return
      // Tauri's binary IPC delivers an ArrayBuffer on macOS and WebView2.
      const bytes = data instanceof ArrayBuffer ? data : new Uint8Array(data).buffer
      const message: GraphRequest = {
        kind: 'layout', data: bytes, branches: graphBranches, defaultBranchTips: current.defaultBranchTips, changes,
        heads: [...extraHeads, ...current.mergeHeads, ...(current.head ? [current.head] : [])], openedFolds,
      }
      instance.postMessage(message, [bytes])
    }).catch(failed)
  }

  function markReady() {
    if (measured) return
    const instance = worker
    const root = snapshot.root
    void tick().then(() => {
      if (measured || instance !== worker) return
      measured = true
      onready?.(root)
    })
  }

  async function loadLabels(oids: string[]) {
    const instance = worker
    loadingLabels = true
    try {
      const result = await api.graphLabels(oids)
      if (instance !== worker) return
      const next = new Map(labels)
      for (const oid of oids) next.set(oid, null)
      for (const label of result) next.set(label.oid, label)
      const shown = new Set(graph.nodes.map(node => node.oid))
      for (const oid of next.keys()) {
        if (next.size <= 2048) break
        if (!shown.has(oid)) next.delete(oid)
      }
      labels = next
      markReady()
    } catch (error) {
      if (instance === worker) {
        labels = new Map([...labels, ...oids.map(oid => [oid, null] as const)])
        report(error)
        markReady()
      }
    } finally {
      if (instance === worker) loadingLabels = false
    }
  }

  function moveCamera(target: Camera, duration: number, done?: () => void) {
    cancelAnimationFrame(cameraFrame)
    if (!duration || reducedMotion()) {
      camera = target
      done?.()
      return
    }
    const start = camera
    const correction = cameraCorrection
    const began = performance.now()
    function animate(now: number) {
      const progress = Math.min(1, (now - began) / duration)
      const ease = 1 - (1 - progress) ** 3
      const scale = start.scale + (target.scale - start.scale) * ease
      camera = { x: start.x + (target.x - start.x) * ease,
        y: start.y + (target.y - start.y) * ease - (cameraCorrection - correction) * scale, scale }
      if (progress < 1) cameraFrame = requestAnimationFrame(animate)
      else done?.()
    }
    cameraFrame = requestAnimationFrame(animate)
  }

  function anchorElement(key: string) {
    // Outgoing labels can remain mounted at stale positions during a camera move.
    const matches = viewport?.querySelectorAll<HTMLElement>('[data-anchor="' + CSS.escape(key) + '"]')
    return matches && Array.from(matches).find(element => !element.closest('[inert]'))
  }

  function anchorRect(key: string) {
    const element = anchorElement(key)
    if (!element?.getClientRects().length || !viewport) return
    const view = viewport.getBoundingClientRect()
    const rect = element.getBoundingClientRect()
    return { left: rect.left - view.left, top: rect.top - view.top, width: rect.width, height: rect.height }
  }

  /** Focus requests that do not come from clicking the node place it at the center of the visible area. */
  function focusNode(point: Point, done?: () => void) {
    const screen = screenPoint(point)
    const right = width - (panelTarget ? panelWidth : 0)
    const x = Math.round(right / 2 - screen.x)
    const y = Math.round(height / 2 - screen.y)
    if (x || y) moveCamera({ ...camera, x: camera.x + x, y: camera.y + y }, 320, done)
    else done?.()
  }

  function seek(key: string, select = false, target?: GraphTarget) {
    cancelAnimationFrame(cameraFrame)
    arrived = undefined
    pendingSeek = { id: ++seekId, key, select, target }
    locating = true
    if (layoutReady && !awaitingLayoutView) send({ kind: 'locate', id: seekId, key })
  }

  function cancelSeek() {
    if (pendingSeek) cancelAnimationFrame(cameraFrame)
    seekId++
    finishSeek()
  }

  function finishSeek() {
    pendingSeek = undefined
    arrived = undefined
    locating = false
  }

  function targetKey(target: GraphTarget) {
    if (target.kind === 'branch') return branches.has(target.reference) ? branchNodeKey(target.reference) : null
    const tree = worktreesByPath.get(target.path)
    if (!tree) return null
    return checkoutNodeKey(tree.path === snapshot.root ? snapshot.branch : tree.branch, tree.head, branches)
  }

  function missingTarget() {
    cancelSeek()
    report('グラフで移動先が見つかりません\n対象を確認し直してください')
  }

  function jump(target: GraphTarget) {
    if (!visible || operation || deletion) return
    const key = targetKey(target)
    if (!key) { missingTarget(); return }
    contextMenu.close()
    seek(key, false, target)
  }

  function selectWorktree(path: string, showInspector = inspector || !!pullPanel) {
    inspector = showInspector
    selection = { kind: 'worktree', path }
  }

  function setNodes(nodes: Selection[]) {
    selection = nodes.length ? { kind: 'nodes', nodes } : null
  }

  function worktreeAnchor(tree: GraphWorktree) {
    return 'worktree:' + tree.path
  }

  function targetAnchor(target: GraphTarget) {
    if (target.kind === 'branch') return 'branch:' + target.reference
    const tree = worktreesByPath.get(target.path)
    return tree && worktreeAnchor(tree)
  }

  function focusTarget(target: GraphTarget, id: number) {
    if (id !== seekId || !visible || !viewport) return
    const closing = document.querySelector<HTMLDialogElement>('dialog[open].closing')
    if (closing) {
      closing.addEventListener('close', () => focusTarget(target, id), { once: true })
      return
    }
    const key = targetAnchor(target)
    if (key) anchorElement(key)?.focus({ preventScroll: true })
  }

  function worktreeCreated(reference: string) {
    worktreeSource = null
    if (!visible) return
    const tree = worktrees.find(tree => tree.branch === reference)
    if (tree) jump({ kind: 'worktree', path: tree.path })
    else report('ワークツリーは作成されましたが、グラフで移動先を確認できませんでした')
  }
  function selectionOid(selection: Selection) {
    return selection.kind === 'commit' ? selection.oid : branches.get(selection.reference)?.oid ?? null
  }
  function isUndoTarget(selection: MenuTarget) {
    return !!snapshot.branch && (selection.kind === 'commit' ? selection.oid === snapshot.head
      : selection.kind === 'branch' && selection.reference === snapshot.branch && selectionOid(selection) === snapshot.head)
  }
  function commitTitle(oid: string) { return labels.get(oid)?.title }
  function same(a: Selection, b: Selection) {
    return a.kind === 'commit' ? b.kind === 'commit' && a.oid === b.oid : b.kind === 'branch' && a.reference === b.reference
  }
  function selectionIndex(selection: Selection) { return choice.findIndex(item => same(item, selection)) }

  function animateNodeSelection(button: HTMLButtonElement, selected: boolean) {
    let animation: Animation | undefined
    return {
      update(next: boolean) {
        const newlySelected = next && !selected
        selected = next
        if (!newlySelected || reducedMotion()) return

        // Animate the marker around its center, leaving the label and hit area in place.
        const marker = button.querySelector('.node-dot, .node-label > svg')
        if (!marker) return
        animation?.cancel()
        animation = marker.animate([
          { scale: '1', easing: 'ease-out' },
          { scale: '1.35', offset: .4, easing: 'ease-in-out' },
          { scale: '1' },
        ], { duration: motionDuration })
      },
      destroy() { animation?.cancel() },
    }
  }

  function clickNode(event: MouseEvent, selection: MenuTarget) {
    cancelSeek()
    const multiple = event.metaKey || event.ctrlKey || event.shiftKey
    const remoteDetail = selection.kind === 'commit' && pullPanel && 'oid' in pullPanel
      && pullPanel.details && pullPanel.oid === selection.oid
    const selected = inspector && !pullPanel && (selection.kind === 'worktree'
      ? selectedWorktree === selection.path : selectionIndex(selection) !== -1)
    if (!multiple && !operation && !deletion && (selected || remoteDetail || menu?.anchor === event.currentTarget)) {
      contextMenu.toggle(event, selection, { atPointer: false })
    } else if (selection.kind === 'worktree') selectWorktree(selection.path, true)
    else choose(selection, multiple)
  }

  function mergeTargetBlocked(branch: Pick<Branch, 'remote' | 'reference'> | undefined) {
    const source = mergeSource?.kind === 'branch' ? branches.get(mergeSource.reference) : undefined
    if (openingPull) {
      // A pull request merges into a branch on GitHub, so only remote branches can be the base.
      if (!branch || !branch.remote) return 'プルリクエストの取り込み先にはリモートブランチを選んでください'
      if (source && (source.reference === branch.reference || source.upstream === branch.reference)) return '取り込み元と同じブランチです'
      return undefined
    }
    if (!branch) return 'マージ先にはローカルブランチを選んでください'
    if (branch.remote) return 'リモートブランチにはマージできません'
    if (mergeSource?.kind === 'branch' && mergeSource.reference === branch.reference) return 'マージ元と同じブランチです'
    return undefined
  }

  /** Why a pull request cannot be opened from `selection`, or undefined when it can. */
  function pullRequestBlocked(selection: Selection) {
    if (githubCommunication === undefined) return reasons.noRemote
    if (!githubCommunication) return reasons.offline
    const branch = selection.kind === 'branch' ? branches.get(selection.reference) : undefined
    if (!branch) return 'プルリクエストはブランチから作成します'
    if (!branch.remote && !branch.upstream) return 'ブランチを Push してから作成してください'
    return undefined
  }

  function canMergeInto(branch: Pick<Branch, 'remote' | 'reference'>) {
    return !!mergeSource && !mergeTargetBlocked(branch)
  }

  function selectTarget(reference: string) {
    const branch = branches.get(reference)
    if (selectionOperation && (!busy || openingPull) && branch && canMergeInto(branch)) operation = { ...selectionOperation, target: reference }
  }

  function executeMerge() {
    if ((busy && !openingPull) || !mergeSource || !mergeTarget || !canMergeInto(mergeTarget)) return
    if (mergeMethod === 'pull_request') {
      if (mergeSource.kind !== 'branch') return
      // Read both ends before closing the bar: closing clears the derived source and target.
      const head = mergeSource.reference
      const base = mergeTarget.reference
      cancelOperation()
      void api.openPullRequest(base, head).catch(report)
      return
    }
    const action = { kind: 'merge' as const, source: mergeSource, target: mergeTarget.reference, mode: mergeMethod }
    cancelOperation()
    void run(action)
  }

  function startOperation(kind: 'merge' | 'compare', source: Selection, method?: MergeMethod) {
    cancelSeek()
    cancelAnimationFrame(cameraFrame)
    inspector = false
    setNodes([source])
    operation = { kind, source, method }
    viewport?.focus({ preventScroll: true })
  }

  function cancelOperation() {
    operation = null
    viewport?.focus({ preventScroll: true })
  }

  async function startSquash(source: Selection) {
    const context = historyEdits.target()
    if (!context || busy || squashBlocked) return
    cancelSeek()
    cancelAnimationFrame(cameraFrame)
    const current: SquashOperation = { kind: 'squash', context, remoteTips, candidates: null, selected: new Set(), preparing: false }
    operation = current
    viewport?.focus({ preventScroll: true })
    const oid = selectionOid(source)
    try {
      const commits = await api.squashCandidates(context.expected)
      if (operation !== current) return
      const candidates = new Map(commits.length < 2 ? [] : commits.map((id, index) => [id, index]))
      operation = { ...current, candidates, selected: new Set(oid && candidates.has(oid) ? [oid] : []) }
    } catch (error) {
      if (operation !== current) return
      cancelOperation()
      report(error)
    }
  }

  function toggleSquash(oid: string) {
    if (busy || !squash?.candidates?.has(oid) || squash.preparing) return
    const selected = new Set(squash.selected)
    if (selected.has(oid)) selected.delete(oid)
    else selected.add(oid)
    operation = { ...squash, selected }
  }

  async function prepareSquash() {
    if (busy || !squash || squash.preparing || !squashReady || !historyEdits.validate(squash.context)) return
    const current = { ...squash, preparing: true }
    const commits = [...current.selected]
    operation = current
    try {
      const messages = await api.squashMessages(current.context.expected, commits)
      if (operation !== current) return
      const picking = { ...current, preparing: false }
      operation = picking
      historyEdits.squash(current.context, commits, messages, () => {
        if (operation === picking) cancelOperation()
      })
    } catch (error) {
      if (operation !== current) return
      operation = { ...current, preparing: false }
      report(error)
    }
  }

  function roleLabel(selection: Selection) {
    if (selectionOperation) {
      if (same(selection, selectionOperation.source)) return selectionOperation.kind === 'merge' ? '取り込み元' : '変更前'
      if (selection.kind === 'branch' && selection.reference === selectionOperation.target) return '取り込み先'
    } else if (comparison && inspector) {
      if (same(selection, comparison[0])) return '変更前'
      if (same(selection, comparison[1])) return '変更後'
    }
    return ''
  }

  function choose(selection: Selection, multiple = false, showInspector = true) {
    if (deletion) return
    if (squash) {
      if (selection.kind === 'commit') toggleSquash(selection.oid)
      return
    }
    if (mergeSource) {
      if (selection.kind === 'branch') selectTarget(selection.reference)
      return
    }
    if (selection.kind === 'commit' && graph.nodes.some(node => node.oid === selection.oid && node.githubOnly)) {
      if (!operation) {
        selectPullTarget({ oid: selection.oid, details: true })
      }
      return
    }
    parent = 0
    if (selectionOperation) {
      if (same(selection, selectionOperation.source)) return
      setNodes([selectionOperation.source, selection])
      operation = null
    } else if (multiple) {
      setNodes(selectionIndex(selection) !== -1 ? choice.filter(item => !same(item, selection)) : [...choice.slice(-1), selection])
    } else setNodes([selection])
    inspector = showInspector && choice.length > 0
    if (choice.length === 2) expanded = true
  }

  async function move(selection: Selection) {
    const tracking = selection.kind === 'branch' && branches.get(selection.reference)?.remote === true
      && !snapshot.branches.some(branch => branch.upstream === selection.reference)
    if (tracking && !await askConfirm('このリモートブランチのローカル追跡ブランチを作成しますか？')) return
    if (selection.kind === 'commit' && !await askConfirm('このコミットを detached HEAD で開きますか？')) return
    await run({ kind: 'move', selection, create_tracking: tracking })
  }

  async function pick(kind: 'revert' | 'cherry_pick', selection: Selection) {
    const oid = selectionOid(selection)
    if (!oid) return
    let parents = graph.nodes.find(node => node.oid === oid)?.parents
    if (parents === undefined) {
      try { parents = (await api.commit(oid)).parents.length }
      catch (error) { report(error); return }
    }
    let mainline = null
    if (parents > 1) {
      const chosen = await askText('基準の親 (1〜' + parents + ')', '1')
      if (chosen === null) return
      const index = Number(chosen)
      if (!Number.isInteger(index) || index < 1 || index > parents) { report('比較する親の番号を指定してください'); return }
      mainline = index - 1
    }
    if (kind === 'cherry_pick' && !await askConfirm(api.selectionLabel(selection) + ' を現在のブランチに取り込みますか？')) return
    await run({ kind, oid, parent: mainline })
  }

  async function editBranch(action: EditBranchAction, onError: (message: string) => void) {
    const to = 'refs/heads/' + action.name
    const rename = action.branch !== to ? { from: action.branch, to } : undefined
    if (rename) branchRename = rename
    const saved = await run(action, onError)
    if (!saved && branchRename === rename) branchRename = undefined
    return saved
  }

  async function startDeletion(branch: Branch) {
    if (busy || deletion) return
    inspector = false
    operation = null
    cancelSeek()
    const id = ++deletionId
    deletion = { id, branch }
    void tick().then(() => { if (deletion?.id === id) deletionCancel?.focus({ preventScroll: true }) })
    try {
      const plan = await api.branchDeletionPreview(branch.reference)
      if (deletion?.id !== id) return
      if (plan.tip !== branch.oid) throw new Error('ブランチの先端が変わりました\n対象を確認し直してください')
      deletion = { id, branch, plan }
      if (layoutReady) sendDeletion(id, branch.reference, plan)
    } catch (error) {
      if (deletion?.id !== id) return
      closeDeletion()
      report(error)
    }
  }

  function sendDeletion(id: number, reference: string, plan: BranchDeletionPreview) {
    send({ kind: 'deletion', id, reference, removed: plan.removed.filter(oid => !retainedByPull.has(oid)) })
  }

  function closeDeletion(restore = false) {
    if (!deletion) return
    deletion = null
    cancelAnimationFrame(cameraFrame)
    if (layoutReady) layoutView = requestGraphView({ clearDeletion: true, anchorY: (height / 2 - camera.y) / camera.scale })
    if (restore) viewport?.focus({ preventScroll: true })
  }

  async function executeDeletion() {
    const current = deletion
    if (busy || !current?.ready || !current.plan) return
    await run({ kind: 'delete_branch', branch: current.branch.reference, preview: current.plan.version })
    if (deletion?.id === current.id) closeDeletion(true)
    else if (visible && !deletion) viewport?.focus({ preventScroll: true })
  }

  function focusDeletion(area: GraphBounds & { tip: Point }) {
    const panelWidth = Math.min(290, width * .39)
    const availableWidth = Math.max(1, width - panelWidth - 60)
    const availableHeight = Math.max(1, height - 130)
    const spanX = area.right - area.left + 180
    const spanY = area.bottom - area.top + 60
    const scale = Math.max(.22, Math.min(Math.max(.8, camera.scale), availableWidth / spanX, availableHeight / spanY))
    const target = {
      scale,
      x: 28 + (spanX * scale > availableWidth
        ? availableWidth * .45 - area.tip.x * scale
        : (availableWidth - spanX * scale) / 2 - (area.left - 14) * scale),
      y: 45 + (spanY * scale > availableHeight
        ? availableHeight * .4 - area.tip.y * scale
        : (availableHeight - (area.bottom - area.top) * scale) / 2 - area.top * scale),
    }
    moveCamera(target, 360)
  }

  async function removeWorktree(path: string) {
    const root = snapshot.root
    const canRemove = () => visible && !busy && snapshot.root === root &&
      worktreeRemovalState(snapshot, snapshot.worktrees.find(tree => tree.path === path)) === 'enabled'
    if (canRemove() && await askConfirm(path + '\nこのワークツリーを削除しますか？') && canRemove()) {
      await run({ kind: 'remove_worktree', path })
    }
  }

  function menuItems(selection: MenuTarget): MenuItem[] {
    if (selection.kind === 'worktree') {
      const { path } = selection
      const tree = worktreesByPath.get(path)
      const items: MenuItem[] = [
        {
          label: 'ワークツリーに移動', icon: 'move', tone: 'change',
          disabled: reasonOf(busy && reasons.busy, !tree && 'ワークツリーが見つかりません', path === snapshot.root && '現在のワークツリーです'),
          action: () => openWorktree(path, false),
        },
        {
          label: 'IDE で開く', icon: 'external', title: 'IDE 設定で選んだ IDE を使う',
          disabled: reasonOf(busy && reasons.busy, !tree && 'ワークツリーが見つかりません'),
          action: () => openInIde(path).catch(report),
        },
        {
          label: 'ハーネス CLI で開く', icon: 'external',
          title: communication ? 'AI 設定のワークツリー起動用ハーネスを使う' : '通信設定をオンにすると起動できます',
          disabled: reasonOf(busy && reasons.busy, !tree && 'ワークツリーが見つかりません', !communication && reasons.offline),
          action: () => openHarness(path).catch(report),
        },
      ]
      const removalState = worktreeRemovalState(snapshot, tree)
      if (removalState !== 'hidden') {
        items.push({
          label: 'ワークツリーを削除', icon: 'trash', tone: 'remove', divider: true,
          disabled: reasonOf(busy && reasons.busy, tree && worktreeRemovalBlocked(tree)), action: () => removeWorktree(path),
        })
      }
      return items
    }
    const details: MenuItem = { label: '詳細を表示', icon: selection.kind === 'branch' ? 'branch' : 'commit', action: () => choose(selection) }
    const branch = selection.kind === 'branch' ? branches.get(selection.reference) : undefined
    const external: MenuItem = {
      label: 'GitHub で開く', icon: 'external',
      disabled: githubCommunication === undefined ? reasons.noRemote : !githubCommunication && reasons.offline,
      action: () => branch?.remote ? api.external('branch', branch.reference).catch(report)
        : api.external('commit', selectionOid(selection) ?? undefined).catch(report),
    }
    if (selection.kind === 'commit' && graph.nodes.some(node => node.oid === selection.oid && node.githubOnly)) return [details, external]
    const items: MenuItem[] = [
      details,
      { label: 'ここから比較', icon: 'compare', action: () => startOperation('compare', selection) },
      { label: 'ここへ移動', icon: 'move', tone: 'change', divider: true, disabled: busy && reasons.busy, action: () => move(selection) },
      { label: 'マージ', icon: 'merge', tone: 'change', children: [
        { label: 'マージ', term: 'Merge', icon: 'merge', tone: 'change', disabled: busy && reasons.busy,
          action: () => startOperation('merge', selection, 'merge') },
        { label: '1 つのコミットにまとめてマージ', term: 'Squash', icon: 'merge', tone: 'change', disabled: busy && reasons.busy,
          action: () => startOperation('merge', selection, 'squash') },
        { label: 'リベースしてマージ', term: 'Rebase', icon: 'merge', tone: 'change', disabled: busy && reasons.busy,
          action: () => startOperation('merge', selection, 'rebase') },
        { label: 'プルリクエストを作成', term: 'Pull request · GitHub で開く', icon: 'external', divider: true,
          disabled: pullRequestBlocked(selection), action: () => startOperation('merge', selection, 'pull_request') },
      ] },
      { label: branch?.remote ? 'ローカルブランチを作成' : 'ここからブランチを作成', icon: 'branch', tone: 'add', disabled: busy && reasons.busy, action: async () => {
        const name = branch?.remote
          ? await askText(branch.name + ' を追跡するローカルブランチ名', branch.name.slice(branch.name.indexOf('/') + 1))
          : await askText('新しいブランチ名')
        if (name) await run({ kind: 'create_branch', name, start: selection })
      } },
      ...(branch ? [{ label: 'ワークツリーを作成', icon: 'worktree', tone: 'add', disabled: busy && reasons.busy,
        action: () => { worktreeSource = branch },
      } satisfies MenuItem] : []),
      ...(snapshot.head && isUndoTarget(selection) ? [historyEdits.undoItem(snapshot.head, api.commit)] : []),
      ...(snapshot.head && snapshot.branch ? [{
        label: 'コミットをまとめる', term: 'Squash', icon: 'merge', tone: 'change' as const,
        disabled: reasonOf(busy && reasons.busy, squashBlocked), action: () => startSquash(selection),
      }] : []),
      { label: 'このコミットの変更を取り込む', term: 'Cherry-pick', icon: 'cherry', tone: 'change', divider: true, disabled: busy && reasons.busy, action: () => pick('cherry_pick', selection) },
      { label: '変更を打ち消すコミットを作る', term: 'Revert', icon: 'revert', tone: 'change', disabled: busy && reasons.busy, action: () => pick('revert', selection) },
      external,
    ]
    if (branch && !branch.remote) {
      items.push({
        label: 'ブランチを編集', icon: 'edit', tone: 'change', divider: true, disabled: busy && reasons.busy,
        action: () => { editingBranch = branch },
      }, {
        label: 'ローカルブランチを削除', icon: 'trash', tone: 'remove',
        disabled: reasonOf(busy && reasons.busy, snapshot.worktrees.some(tree => tree.branch === branch.reference) && 'ワークツリーでチェックアウト中のブランチです'),
        action: () => startDeletion(branch),
      })
    }
    return items
  }

  function showMenu(event: MouseEvent, selection: MenuTarget) {
    if (!operation && !deletion) contextMenu.open(event, selection, Boolean(event.clientX || event.clientY))
  }
  function keyboardMenu(event: KeyboardEvent, selection: MenuTarget) {
    if (!operation && !deletion && isContextMenuKey(event)) contextMenu.open(event, selection)
  }

  function relative(event: { clientX: number; clientY: number }): Point {
    const rect = viewport?.getBoundingClientRect()
    return { x: event.clientX - (rect?.left ?? 0), y: event.clientY - (rect?.top ?? 0) }
  }

  function position(next: Camera, duration = 0) {
    if (pendingSeek) cancelSeek()
    moveCamera({
      x: Math.max(Math.min(-width * .4, width * .45 - size.x * next.scale), Math.min(width * .6, next.x)),
      y: Math.max(Math.min(-height * .55, height * .4 - size.y * next.scale), Math.min(height * .6, next.y)),
      scale: next.scale,
    }, duration)
  }

  const worktreeMarkerOffset = (node: GraphNode) => node.incomingLeft ? -18 : 0
  function nodeWorktrees(node: GraphNode) {
    const trees = worktreesAt.get(graphNodeKey(node)) ?? []
    if (!node.branchAliases) return trees
    return trees.concat(node.branchAliases.flatMap(branch => worktreesAt.get(branchNodeKey(branch.reference)) ?? []))
  }
  const worktreeMarkers = $derived(frame.nodes.flatMap(node => {
    return !node.leaving && ((shownHead && graphNodeHasKey(node, shownHead)) || nodeWorktrees(node).length)
      ? [{ x: node.x, y: node.y + worktreeMarkerOffset(node) }] : []
  }).sort((a, b) => a.y - b.y))
  const pullBadgeHeight = 18

  function belowWorktreeMarkers(node: GraphNode, top: number, height: number) {
    // The worktree markers stay attached to their node. Text in the lane on
    // their left moves only when it intersects that fixed marker row.
    const markerClearance = 8
    for (const marker of worktreeMarkers) {
      const distance = marker.x - node.x
      if (distance <= 0 || distance > lanePitch) continue
      const center = marker.y - node.y
      if (top < center + markerClearance && top + height > center - markerClearance) {
        top = center + markerClearance
      }
    }
    return top
  }

  function nodeLabelOffset(node: GraphNode) {
    const halfHeight = 10
    const center = node.incomingRight ? -19 : 0
    const height = 2 * halfHeight + (node.branchAliases?.length ?? 0) * branchLabelPitch
    return belowWorktreeMarkers(node, center - halfHeight, height) + halfHeight
  }

  function screenPoint(point: Point): Point {
    return { x: point.x * camera.scale + camera.x, y: point.y * camera.scale + camera.y }
  }

  function zoomCenter(): Point {
    const selectedKey = single?.kind === 'branch' ? branchNodeKey(single.reference) : single?.oid
    for (const key of [selectedKey, selectedWorktree && targetKey({ kind: 'worktree', path: selectedWorktree }), shownHead]) {
      if (!key) continue
      const node = graph.nodes.find(item => graphNodeHasKey(item, key))
      if (!node) continue
      const point = screenPoint(node)
      if (point.x >= 0 && point.x < width && point.y >= 0 && point.y < height) return point
    }
    return { x: width / 2, y: height / 2 }
  }

  function changeZoom(factor: number, point = zoomCenter()) {
    position(zoomCamera(camera, point, point, factor), 160)
  }

  function pointerDown(event: PointerEvent) {
    if (!pointers.size) moved = false
    if (event.target instanceof Element && event.target.closest('[data-graph-control]')) return
    if (event.button !== 0 && event.button !== 1) return
    const point = relative(event)
    if (!pointers.size) press = point
    pointers.set(event.pointerId, point)
    if (pointers.size > 1) { moved = true; dragging = true }
    if (event.button === 1) {
      event.preventDefault()
      viewport?.setPointerCapture(event.pointerId)
    }
  }

  function pointerMove(event: PointerEvent) {
    const old = pointers.get(event.pointerId)
    if (!old) return
    const point = relative(event)
    const other = [...pointers].find(([id]) => id !== event.pointerId)?.[1]
    if (!moved && press && Math.hypot(point.x - press.x, point.y - press.y) >= 4) moved = true
    if (moved) {
      if (!viewport?.hasPointerCapture(event.pointerId)) viewport?.setPointerCapture(event.pointerId)
      dragging = true
      if (other) {
        const before = Math.hypot(old.x - other.x, old.y - other.y)
        const after = Math.hypot(point.x - other.x, point.y - other.y)
        if (before > 0) position(zoomCamera(camera, midpoint(old, other), midpoint(point, other), after / before))
      } else position({ ...camera, x: camera.x + point.x - old.x, y: camera.y + point.y - old.y })
    }
    pointers.set(event.pointerId, point)
  }

  function pointerEnd(event: PointerEvent) {
    pointers.delete(event.pointerId)
    if (!pointers.size) { dragging = false; press = null }
  }

  function keyboardPan(event: KeyboardEvent) {
    if (event.target !== viewport) return
    const delta: Record<string, Point> = {
      ArrowUp: { x: 0, y: 70 }, ArrowDown: { x: 0, y: -70 }, ArrowLeft: { x: 70, y: 0 }, ArrowRight: { x: -70, y: 0 },
    }
    if (delta[event.key]) {
      event.preventDefault()
      position({ ...camera, x: camera.x + delta[event.key].x, y: camera.y + delta[event.key].y }, 160)
    } else if (event.key === '+' || event.key === '-' || event.key === '=') {
      event.preventDefault()
      changeZoom(event.key === '-' ? 1 / 1.2 : 1.2)
    }
  }

  $effect(() => {
    const target = viewport
    if (!target) return
    function wheel(event: WheelEvent) {
      event.preventDefault()
      contextMenu.close()
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? height : 1
      if (event.ctrlKey || event.metaKey) {
        if (!gestureScale && pointers.size < 2) position(zoomCamera(camera, relative(event), relative(event), Math.exp(-event.deltaY * unit * .008)))
      } else {
        position({ ...camera, x: camera.x - event.deltaX * unit, y: camera.y - event.deltaY * unit })
      }
    }
    function gesture(event: Event) {
      event.preventDefault()
      const input = event as Event & { scale: number; clientX: number; clientY: number }
      if (event.type === 'gesturestart') { gestureScale = 1; return }
      if (event.type === 'gestureend') { gestureScale = 0; return }
      if (gestureScale && input.scale > 0 && pointers.size < 2) {
        const point = Number.isFinite(input.clientX) ? relative(input) : undefined
        const center = point ?? zoomCenter()
        position(zoomCamera(camera, center, center, input.scale / gestureScale))
        gestureScale = input.scale
      }
    }
    target.addEventListener('wheel', wheel, { passive: false })
    const names = ['gesturestart', 'gesturechange', 'gestureend']
    for (const name of names) target.addEventListener(name, gesture, { passive: false })
    return () => {
      target.removeEventListener('wheel', wheel)
      for (const name of names) target.removeEventListener(name, gesture)
    }
  })

  $effect(() => {
    if (visible && canvas && dimmedCanvas && width && height) {
      drawGraphEdges(canvas, dimmedCanvas, deletionCanvas, frame, width, height, camera, glowCanvas)
    }
  })
</script>

<svelte:window onkeydown={event => {
  if (event.key === 'Escape' && visible && operation && !event.defaultPrevented && !document.querySelector('[role=menu], dialog[open]')) {
    event.preventDefault()
    cancelOperation()
    return
  }
  if (event.key === 'Escape' && visible && panelTarget && !menu && !document.querySelector('[role=menu], dialog[open]')) closePanel()
  if (event.key === 'Escape' && visible && deletion && !busy) {
    event.preventDefault()
    closeDeletion(true)
  }
}} />

<div class="graph" class:merge-picking={!!mergeSource}>
  {#if squash}
    <GraphOperationBar kind="squash" {copyText} cancel={cancelOperation} execute={prepareSquash}
      busy={reasonOf(busy && reasons.busy, squash.preparing && 'コミットメッセージを読み込み中です')}
      squashCount={squash.selected.size} squashAvailable={squash.candidates?.size} {squashReady} />
  {:else if selectionOperation}
    <GraphOperationBar kind={selectionOperation.kind} source={selectionOperation.source} target={mergeTarget} {candidates} {commitTitle} {copyText}
      method={mergeMethod} {selectTarget} cancel={cancelOperation} execute={executeMerge} busy={!openingPull && busy && reasons.busy} />
  {/if}
  <div class="graph-canvas-region">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div class="graph-viewport" data-wheel-scroll role="region" aria-label="コミットグラフ、矢印キーまたはドラッグでパン、+/− またはピンチで拡大縮小" tabindex="0"
    bind:this={viewport} bind:clientWidth={width} bind:clientHeight={height}
    class:dragging class:deletion-preview={!!deletion?.ready}
    onpointerdown={pointerDown} onpointermove={pointerMove} onpointerup={pointerEnd} onlostpointercapture={event => { if (event.target === viewport) pointerEnd(event) }} onpointercancel={pointerEnd}
    onpointerleave={event => { if (!viewport?.hasPointerCapture(event.pointerId)) pointerEnd(event) }}
    onkeydown={keyboardPan} oncontextmenu={event => event.preventDefault()}
    onclickcapture={event => {
      if (moved && event.detail) { event.stopPropagation(); moved = false }
      else if (panelTarget && event.target === viewport) closePanel()
    }}>
    <canvas class="dimmed-edges" bind:this={dimmedCanvas} aria-hidden="true"></canvas>
    <canvas class="edge-glow" bind:this={glowCanvas} aria-hidden="true"></canvas>
    <canvas class="commit-edges" bind:this={canvas} aria-hidden="true"></canvas>
    {#if deletion?.ready}
      <canvas class="deletion-edges" transition:fadeView bind:this={deletionCanvas} aria-hidden="true"></canvas>
    {/if}
    <div class="world" class:overview style:--unit={camera.scale + 'px'} style:--pr-badge-height={pullBadgeHeight} style:--branch-label-pitch={branchLabelPitch}>
      {#each frame.nodes as node (graphNodeKey(node))}
        {@const point = screenPoint(node)}
        {@const labelY = nodeLabelOffset(node)}
        <div class="vertex" style:--label-y={labelY}
          inert={node.leaving || node.opacity === 0} style:opacity={node.opacity} style:scale={node.scale} style:left={point.x + 'px'} style:top={point.y + 'px'} style:--track={graphColor(node.color)}>
          {#if node.fold}
            {@const fold = node.fold}
            {@const title = fold.count + ' 件のコミットを展開'}
            <button class="node fold-node" data-graph-control aria-label={title} data-tooltip={title} onclick={() => expandFold(fold.id)}>
              <svg viewBox="-10 -8 20 16" aria-hidden="true">
                <rect x="-10" y="-8" width="20" height="16" />
                <path d="M-8 -2 C-5 -6 -2 -6 0 -2 S5 2 8 -2 M-8 3 C-5 -1 -2 -1 0 3 S5 7 8 3" />
              </svg>
              <span class="node-label">{fold.count} 件</span>
            </button>
          {:else if node.changesPath !== undefined}
            {@const path = node.changesPath}
            {@const changes = changesByPath.get(path)}
            {@const title = changesTitle(path, changes)}
            <button class="node worktree-node" class:conflicted={!!changes?.conflicts}
              {...unavailable(!!operation && reasons.graphOperation, busy && reasons.busy, !changes && reasons.loading)}
              data-tooltip={title + ' · Changes を開く\n' + path} onclick={() => showWorktreeChanges(path)}>
              <span class="node-dot" aria-hidden="true">
                {#if changes?.conflicts}<Icon name="alert" size={Math.max(10, 14 * camera.scale)} />{:else}☆{/if}
              </span>
              <span class="node-label"><span class="truncate">{title}</span></span>
            </button>
          {:else}
            {@const oid = node.oid}
            {@const head = !!shownHead && graphNodeHasKey(node, shownHead)}
            {@const trees = nodeWorktrees(node)}
            {@const missingCurrentTree = head && !trees.some(tree => tree.path === snapshot.root)}
            {@const remoteCommit = oid ? pulls.labels.get(oid) : undefined}
            {@const label = oid ? labels.get(oid) ?? (remoteCommit && {
              oid: remoteCommit.oid, title: remoteCommit.messageHeadline, author: remoteCommit.author?.name ?? '',
            }) : undefined}
            {@const count = oid ? pulls.envelopes.get(oid)?.reduce((sum, entry) => sum + entry.messages.length, 0) ?? 0 : 0}
            {@const commitDescription = oid ? (label?.title || api.shortOid(oid)) + ' · ' + api.shortOid(oid) : ''}
            <div class="commit-row" class:branch-labels={!!node.branchAliases}>
              {#each [node.branch, ...(node.branchAliases ?? [])] as branch, index (branch?.reference)}
                {@const selection: Selection = branch ? { kind: 'branch', reference: branch.reference } : { kind: 'commit', oid: oid! }}
                {@const anchor = branch ? branchNodeKey(branch.reference) : 'commit:' + oid}
                {@const selected = squash ? !!oid && squash.selected.has(oid) : selectionIndex(selection) !== -1 || anchorKey === anchor}
                {@const pressed = selected || (!!branch && branch.reference === selectionOperation?.target)}
                {@const markedArrow = !!branch && index === 0 && !squash && (selected ||
                  node.branchAliases?.some(alias => selectionIndex({ kind: 'branch', reference: alias.reference }) !== -1))}
                {@const role = squash ? '' : roleLabel(selection)}
                {@const branchHead = branch ? anchor === shownHead : head}
                {@const target = !!branch && canMergeInto(branch)}
                {@const description = branch ? branch.name + ' · ブランチ' : commitDescription}
                <button class="node" data-anchor={anchor} class:heads={branchHead} use:animateNodeSelection={pressed}
                  class:branch-node={!!branch} class:branch-alias={index > 0} class:remote-branch={!!branch && node.remote} class:dimmed-branch={node.dimmed} class:selected={selected} class:endpoint={!!role} class:target
                  class:marked-arrow={markedArrow}
                  class:published={!branch && (node.remote || node.githubOnly)} class:pr-highlight={!!oid && highlighted.has(oid)}
                  class:merge-node={node.parents > 1}
                  class:removing={branch ? deletion?.ready && branch.reference === deletion.branch.reference : !!oid && deletingOids.has(oid)}
                  data-tooltip={branch?.reference ?? description}
                  aria-label={description + (branchHead ? ' · HEAD' : '') + (role ? ' · ' + role : '')}
                  aria-haspopup={operation ? undefined : 'menu'} aria-pressed={pressed}
                  {...unavailable(squash ? reasonOf(!oid && 'まとめられるのはコミットだけです', !squash.candidates && 'まとめられるコミットを確認中です',
                      !!oid && !squash.candidates?.has(oid) && 'このコミットはまとめる対象にできません', busy && reasons.busy, squash.preparing && reasons.working)
                    : mergeSource ? reasonOf(mergeTargetBlocked(branch), !openingPull && busy && reasons.busy)
                    : !!operation && node.githubOnly && 'GitHub にだけあるコミットは選べません')}
                  onclick={event => clickNode(event, selection)}
                  oncontextmenu={event => showMenu(event, selection)} onkeydown={event => keyboardMenu(event, selection)}>
                  {#if branch && index === 0}
                    {@const { halfWidth, tip, tail, notch, strokeWidth } = branchArrow}
                    <svg class="node-dot branch-arrow" viewBox={[-halfWidth, tip, 2 * halfWidth, tail - tip].join(' ')} stroke-width={strokeWidth} aria-hidden="true">
                      <polygon points={`0,${tip} ${halfWidth},${tail} 0,${notch} ${-halfWidth},${tail}`} />
                    </svg>
                  {:else if !branch}
                    <span class="node-dot" aria-hidden="true"></span>
                  {/if}
                  <span class="node-label">
                    {#if branch}<Icon name="branch" size={14 * camera.scale} />
                    {:else if label}<Avatar name={label.author} size={18 * camera.scale} online={communication && visible}
                      profile={remoteCommit?.author?.user?.avatarUrl} />{/if}
                    <span class="truncate">{branch ? branch.name : label ? label.title || 'メッセージなし' : api.shortOid(oid!)}</span>
                  </span>
                  {#if role}<sup>{role}</sup>{/if}
                </button>
              {/each}
              {#if oid && count > 0}
                <button class="pr-mail quiet" data-anchor={'mail:' + oid} data-graph-control data-tooltip={count + ' 件の PR メッセージ'}
                  aria-label={commitDescription + ' · ' + count + ' 件の PR メッセージ'} {...unavailable(!!operation && reasons.graphOperation, !!deletion && reasons.deleting)}
                  aria-pressed={anchorKey === 'mail:' + oid}
                  onclick={() => selectPullTarget({ oid, details: false })}>
                  <Icon name="mail" size={Math.max(10, 13 * camera.scale)} />{count}
                </button>
              {/if}
            </div>
            {#if trees.length || missingCurrentTree}
              <div class="worktree-markers" class:first-lane={node.x === graphOrigin.x}
                style:--marker-count={trees.length + Number(missingCurrentTree)} style:--marker-y={worktreeMarkerOffset(node)}>
                {#each trees as tree (tree.path)}
                  {@const current = tree.path === snapshot.root}
                  <button class="worktree-marker" class:current-worktree={current} data-anchor={worktreeAnchor(tree)} data-graph-control
                    in:receiveRef={{ key: 'worktree:' + tree.path }} out:sendRef={{ key: 'worktree:' + tree.path }}
                    aria-label={(current ? '現在のワークツリー · ' : 'ワークツリー · ') + tree.path} data-tooltip={tree.path}
                    aria-pressed={!squash && selectedWorktree === tree.path} aria-haspopup="menu" {...unavailable(!!operation && reasons.graphOperation, !!deletion && reasons.deleting)}
                    onclick={event => clickNode(event, { kind: 'worktree', path: tree.path })}
                    oncontextmenu={event => showMenu(event, { kind: 'worktree', path: tree.path })}
                    onkeydown={event => keyboardMenu(event, { kind: 'worktree', path: tree.path })}>
                    <span class="truncate">{api.basename(tree.path)}</span>
                  </button>
                {/each}
                {#if missingCurrentTree}
                  <span class="worktree-marker current-worktree"><span class="truncate">{api.basename(snapshot.root)}</span></span>
                {/if}
              </div>
            {/if}
            {#if oid && pullsAt.has(oid)}
              {@const badgeTop = Math.max(node.incomingRight ? 24 : 14, labelY + 12)}
              <div class="pr-badges" style:--pr-badge-y={belowWorktreeMarkers(node, badgeTop, pullBadgeHeight)}>
                {#each pullsAt.get(oid) ?? [] as pull (pull.summary.number)}
                  {@const status = pullState(pull.summary)}
                  {@const atHead = oid === pull.anchor}
                  {@const pullAnchor = 'pull:' + pull.summary.number + ':' + oid}
                  <button class="pr-badge" data-anchor={pullAnchor} data-graph-control class:active={anchorKey === pullAnchor} aria-pressed={anchorKey === pullAnchor}
                    style:--pr-color={status.color} {...unavailable(!!deletion && reasons.deleting, !!operation && reasons.graphOperation)}
                    data-tooltip={status.label + ' · #' + pull.summary.number + ' · ' + pull.summary.title + ' · ' + pull.summary.headRefName}
                    aria-label={status.label + ' · PR #' + pull.summary.number + ' ' + pull.summary.title}
                    onclick={() => openPull(pull.summary.number, oid)}>
                    <Icon name={status.icon} size={Math.max(10, 12 * camera.scale)} />
                    <span class="truncate">{atHead ? '#' + pull.summary.number + ' · ' + pull.summary.title + ' · ' + pull.summary.headRefName : 'PR #' + pull.summary.number}</span>
                  </button>
                {/each}
              </div>
            {/if}
          {/if}
        </div>
      {/each}
    </div>
  </div>

  <div class="graph-tools">
      <LoadingSpinner pending={locating}>
        <div class="graph-mode" transition:flyView={{ y: -6 }}><span class="spinner" role="status" aria-label="グラフ上の位置を検索中"></span><button class="icon quiet" aria-label="検索を中止" onclick={cancelSeek}><Icon name="close" /></button></div>
      </LoadingSpinner>
  </div>

  {#if empty}
    <div class="graph-empty empty" transition:fadeView><Icon name="graph" size={30} /><h2>コミットがありません</h2></div>
  {/if}
  </div>
  <LoadingSpinner pending={loading && !locating && !switchingWorktree} label="グラフを読み込み中" />

  <div class="graph-bottom" bind:this={bottomControls}>
    {#if visible && !deletion && !operation}
      <div class="graph-navigation" transition:slideView>
        <GraphJump branches={snapshot.branches} {worktrees} root={snapshot.root} selectedBranch={selectedBranch?.reference} {selectedWorktree} {jump} />
      </div>
    {/if}
    <div class="graph-controls" aria-label="グラフの表示操作">
      <button class="quiet" {...unavailable(!headKey && 'HEAD がグラフに表示されていません', locating && 'HEAD へ移動中です', !!deletion && reasons.deleting)} data-tooltip="現在の HEAD を表示" onclick={() => { if (headKey) seek(headKey) }}><Icon name="target" />HEAD</button>
    </div>
    {#if snapshot.remotes.length}
      <div class="pr-status graph-hint" transition:slideView>
        {#if !communication}<span>通信オフ</span>
        {:else if pulls.loading}<span role="status">PR を取得中…</span>
        {:else}
          {#if pulls.error}<span role="status" data-tooltip={pulls.error}>PR の取得に失敗</span>{/if}
          {#if pulls.hasMore}<button class="quiet" {...unavailable(pulls.reading !== null && 'PR を取得中です')} onclick={() => pulls.load(snapshot.root, true)}>次の PR を取得</button>{/if}
          <button class="quiet" {...unavailable(pulls.reading !== null && 'PR を取得中です')} onclick={() => pulls.load(snapshot.root)}>
            <Icon name="fetch" size={12} />{pulls.loaded ? 'PR を更新' : 'PR を取得'}
          </button>
        {/if}
      </div>
    {/if}
    <div class="graph-hint">ドラッグでパン · ピンチで拡大縮小{operation ? ' · Esc でキャンセル' : ' · 右クリックで操作'}</div>
  </div>

  {#if deletion}
    <aside class="deletion-panel" transition:scaleOverlay aria-label="ブランチ削除の確認">
      <h2><Icon name="trash" />ブランチを削除</h2>
      <strong class="deletion-branch">{deletion.branch.name}</strong>
      <p aria-live="polite">
        {#if !deletion.ready}
          プレビューを読み込み中…
        {:else if deletingOids.size}
          強調したノードと線がグラフから消えます（{deletingOids.size} コミット）
        {:else}
          ブランチの矢印と接続線がグラフから消えます
        {/if}
      </p>
      {#if deletion.ready && deletion.plan?.force}<p class="tone-remove" transition:slideView>未マージのブランチです</p>{/if}
      <div class="button-row deletion-actions">
        <button class="quiet" bind:this={deletionCancel} {...unavailable(busy && reasons.busy)} onclick={() => closeDeletion(true)}>キャンセル</button>
        <button class="primary tone-remove" {...unavailable(!deletion.ready && '削除の影響を確認中です', busy && reasons.busy)} onclick={executeDeletion}>
          {deletion.plan?.force ? '強制削除' : '削除を実行'}
        </button>
      </div>
    </aside>
  {/if}

  {#if panelTarget}
    <div class="graph-inspector" style:width={panelWidth + 'px'} transition:flyView={{ x: panelWidth }}>
      <button class="resize-panel quiet icon" data-tooltip={expanded ? 'パネルを狭める' : 'パネルを広げる'}
        aria-label={expanded ? 'パネルを狭める' : 'パネルを広げる'} aria-expanded={expanded} onclick={() => expanded = !expanded}>
        <Icon name={expanded ? 'collapse' : 'expand'} size={15} />
      </button>
      {#if pullPanel}
        <PullRequestPanel pull={selectedPull} oid={panelOid}
          commit={pullPanel && 'oid' in pullPanel && pullPanel.details ? pulls.labels.get(pullPanel.oid) : undefined}
          entries={selectedPull ? pulls.entries.filter(entry => entry.number === selectedPull?.summary.number)
            : panelOid ? pulls.envelopes.get(panelOid) ?? [] : []}
          loading={conversationPulls.some(pull => pulls.reading === pull.summary.number)}
          error={failedConversation && pulls.errors.get(failedConversation.summary.number)}
          retry={() => failedConversation && pulls.retry(failedConversation.summary.number)}
          showPull={openPull} {seek} {report} {copyText} {githubCommunication} />
      {:else if inspectedWorktree}
        <section aria-label="ワークツリーの詳細">
          <InspectorHeader kind="worktree" subject={api.basename(inspectedWorktree.path)} />
          <dl class="worktree-details">
            <dt>パス</dt><dd class="copy-value">
              <span class="copyable">{inspectedWorktree.path}</span>
              <CopyButton value={inspectedWorktree.path} label="ワークツリーのパス" {copyText} />
            </dd>
            <dt>ブランチ</dt><dd>{api.shortRef(inspectedWorktree.branch) || 'detached HEAD'}</dd>
            <dt>HEAD</dt><dd class="copy-value">
              {#if inspectedWorktree.head}
                <code class="copyable" data-tooltip={inspectedWorktree.head}>{api.shortOid(inspectedWorktree.head)}</code>
                <CopyButton value={inspectedWorktree.head} label="コミットID" {copyText} />
              {/if}
            </dd>
          </dl>
        </section>
      {:else if selectedBranch && single}
        {#key selectedBranch.reference}
          <BranchInspector branch={selectedBranch} {snapshot} {visible} {communication} {copyText} {report} onlocate={oid => seek(oid, true)} />
        {/key}
      {:else if single}
        <CommitInspector subject={selectedTitle} {visible} oid={selectionOid(single)} {comparison}
          comparisonVersion={comparison ? JSON.stringify(comparison.map(selectionOid)) : undefined} bind:parent {commitTitle} {copyText} {githubCommunication}
          graphLayout compact={!expanded} onexpand={() => expanded = true} {report} {onsearchpath} swap={() => setNodes([...choice].reverse())} clear={() => setNodes(choice.slice(-1))} />
      {/if}
    </div>
  {/if}
  {#if menu}
    {#key menu}<MenuPanel items={menuItems(menu.item)} title={menu.item.kind === 'worktree' ? api.basename(menu.item.path) : api.selectionLabel(menu.item)} point={menu.point} anchor={menu.anchor} close={contextMenu.close} />{/key}
  {/if}
</div>

{#if editingBranch && visible}
  {#key editingBranch}
    <BranchEditDialog branch={editingBranch} branches={snapshot.branches} {busy} onedit={editBranch} onclose={() => editingBranch = null} />
  {/key}
{/if}
{#if worktreeSource && visible}
  <Modal title="ワークツリーを作成" icon="worktree" onclose={() => { if (!busy) worktreeSource = null }}>
    <div class="worktree-form"><WorktreeForm {snapshot} source={worktreeSource} {busy} {run} oncreated={worktreeCreated} /></div>
  </Modal>
{/if}

<style>
  .graph { display: flex; flex-direction: column; --deletion-color: #fff; height: 100%; position: relative; isolation: isolate; overflow: hidden;
    --graph-panel: rgb(16 18 24 / .66); --graph-panel-line: rgb(255 255 255 / .08);
    --graph-panel-shadow: 0 0 0 1px var(--graph-panel-line), 0 10px 30px rgb(0 0 0 / .55), inset 0 1px 0 rgb(255 255 255 / .05);
    background: radial-gradient(120% 80% at 50% -10%, #0c1220 0%, #05070b 55%, #000 100%); }
  .graph-canvas-region { position: relative; flex: 1; min-height: 0; }
  .graph-viewport { --dimmed-opacity: .3; position: absolute; inset: 0; overflow: hidden; overscroll-behavior: none; touch-action: none; user-select: none; cursor: grab; }
  .graph-viewport.dragging, .graph-viewport.dragging :global(button) { cursor: grabbing; }
  canvas, .world { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }
  /* A GPU-blurred copy of the visible edges gives every lane a soft neon halo. */
  .edge-glow { filter: blur(7px) saturate(1.35); opacity: .6; transition: opacity var(--view-duration) ease-out; }
  .deletion-preview .edge-glow { opacity: .18; }
  /* Composite all dimmed strokes together so their overlaps stay equally transparent. */
  .dimmed-edges { opacity: var(--dimmed-opacity); }
  .dimmed-edges, .commit-edges { transition: opacity var(--view-duration) ease-out; }
  .deletion-preview .commit-edges { opacity: .5; }
  .deletion-preview .dimmed-edges { opacity: .17; }
  .vertex { position: absolute; width: 0; height: 0; }
  .commit-row {
    position: absolute; display: flex; align-items: center; width: max-content;
    left: calc(-11 * var(--unit)); top: calc(-14 * var(--unit)); gap: calc(4 * var(--unit));
  }
  .commit-row .node { position: relative; left: auto; top: auto; }
  .branch-labels { flex-direction: column; align-items: flex-start; gap: 0;
    top: calc(-.5 * var(--branch-label-pitch) * var(--unit)); }
  .branch-labels .node { height: calc(var(--branch-label-pitch) * var(--unit)); top: calc(var(--label-y) * var(--unit)); }
  .branch-labels .node-label, .branch-labels .node sup { transform: none; }
  .branch-labels .branch-arrow { transform: translateY(calc(-1 * var(--label-y) * var(--unit))); }
  .branch-labels .branch-alias { padding-left: calc(28 * var(--unit)); }
  .pr-mail { pointer-events: auto; color: #d9c4ff; gap: 3px; min-height: 0; padding: 1px 3px;
    background: #181222; font: max(9px, calc(10 * var(--unit))) var(--mono); }
  .overview .pr-mail:not([aria-pressed="true"]) { display: none; }
  .pr-mail[aria-pressed="true"] { background: #402965; color: #f0e4ff; }
  .node.pr-highlight .node-dot { border-color: #cfacff; }
  .node.pr-highlight .node-label { color: #dfcbff; }
  .pr-badge { flex: 0 1 auto; min-width: 0; color: var(--pr-color); background: #1e1827; }
  .pr-badge.active { background: color-mix(in srgb, var(--pr-color) 30%, #1e1827); color: var(--text-strong); }
  .pr-status { pointer-events: auto; max-width: 280px; }
  .pr-status button { font-size: inherit; }
  .node, .pr-badge { pointer-events: auto; white-space: nowrap; }
  .node {
    position: absolute; left: calc(-11 * var(--unit)); top: calc(-14 * var(--unit)); display: flex; align-items: center;
    gap: calc(10 * var(--unit)); padding: 0 0 0 calc(4 * var(--unit)); height: calc(28 * var(--unit)); min-height: 0;
    background: transparent; border-radius: 2px;
  }
  .node:hover:not(:disabled), .node:active:not(:disabled) { background: transparent; }
  .fold-node { left: calc(-16 * var(--unit)); padding-left: calc(5 * var(--unit)); color: var(--track); }
  .fold-node svg { width: calc(22 * var(--unit)); height: calc(18 * var(--unit)); flex: none; }
  .fold-node rect { fill: #05070b; }
  .fold-node path { fill: none; stroke: currentColor; stroke-linecap: round; stroke-width: 1.8; }
  .fold-node:hover, .fold-node:focus-visible { color: #fff; }
  .fold-node:focus-visible .node-label { color: var(--text-strong); }
  .node-dot { width: calc(14 * var(--unit)); height: calc(14 * var(--unit)); border: max(1px, calc(2 * var(--unit))) solid var(--track);
    border-radius: 50%; background: color-mix(in srgb, var(--track) 16%, #05070b); flex: 0 0 auto;
    box-shadow: 0 0 calc(10 * var(--unit)) color-mix(in srgb, var(--track) 55%, transparent);
    transition: border-color var(--view-duration) ease-out, background-color var(--view-duration) ease-out, box-shadow var(--view-duration) ease-out; }
  .node:hover:not(:disabled, .selected) .node-dot:not(.branch-arrow) {
    box-shadow: 0 0 0 calc(3 * var(--unit)) color-mix(in srgb, var(--track) 22%, transparent), 0 0 calc(14 * var(--unit)) color-mix(in srgb, var(--track) 70%, transparent); }
  .worktree-node .node-dot {
    display: flex; align-items: center; justify-content: center; border: 0; background: transparent; box-shadow: none;
    text-shadow: 0 0 calc(8 * var(--unit)) var(--track);
    color: var(--track); font-size: max(10px, calc(16 * var(--unit))); line-height: 1;
  }
  .worktree-node.conflicted .node-dot, .worktree-node.conflicted .node-label { color: #ffb766; }
  .published .node-dot { background: var(--track); }
  .merge-node .node-dot { border-radius: 2px; transform: rotate(45deg); }
  .branch-node .branch-arrow {
    width: calc(14 * var(--unit)); height: calc(14 * var(--unit)); margin-left: 0;
    overflow: visible; color: var(--track); border: 0; border-radius: 0; background: transparent; box-shadow: none;
    filter: drop-shadow(0 0 calc(4 * var(--unit)) color-mix(in srgb, currentColor 70%, transparent));
    fill: none; stroke: currentColor; stroke-linejoin: round;
    transition: opacity var(--view-duration) ease-out, color var(--view-duration) ease-out;
  }
  .remote-branch .branch-arrow { fill: currentColor; }
  .dimmed-branch .branch-arrow { opacity: var(--dimmed-opacity); }
  .commit-row:not(.branch-labels) .branch-node.removing .branch-arrow { color: var(--deletion-color); }
  .worktree-markers { --marker-space: calc(132 * var(--unit)); --marker-gap: calc(5 * var(--unit));
    position: absolute; display: flex; align-items: center;
    width: max-content; max-width: var(--marker-space); gap: var(--marker-gap);
    top: calc(var(--marker-y) * var(--unit)); right: calc(10 * var(--unit)); transform: translateY(-50%); }
  .worktree-markers.first-lane { --marker-space: calc(76 * var(--unit)); }
  .worktree-marker { display: flex; align-items: center; min-width: 0; min-height: 0; padding: 0; gap: calc(4 * var(--unit));
    max-width: calc((var(--marker-space) + var(--marker-gap)) / var(--marker-count) - var(--marker-gap));
    color: #8fb7e1; background: transparent; font: 550 calc(11 * var(--unit)) / 1.15 var(--mono); }
  .worktree-marker.current-worktree { color: #f55b6e; }
  .worktree-marker::after { content: ''; flex: none; width: calc(8 * var(--unit)); height: calc(12 * var(--unit));
    background: currentColor; clip-path: polygon(0 0, 100% 50%, 0 100%); }
  button.worktree-marker { pointer-events: auto; }
  button.worktree-marker:hover:not(:disabled), button.worktree-marker:active:not(:disabled),
  button.worktree-marker[aria-pressed="true"] { background: transparent; text-decoration: underline; }
  .node-label { display: flex; align-items: center; gap: calc(6 * var(--unit)); text-align: left; width: max-content;
    max-width: calc(203 * var(--unit)); font-size: calc(12 * var(--unit)); font-weight: 400;
    transition: color var(--view-duration) ease-out; }
  .node-label > :global(svg) { flex: none; }
  .node-label, .pr-mail, .node sup { transform: translateY(calc(var(--label-y) * var(--unit))); }
  .node:hover:not(:disabled) .node-label { color: var(--text-strong); text-decoration: underline; }
  .node sup { padding: 1px 5px; white-space: nowrap; border-radius: 999px; background: rgb(255 255 255 / .08);
    box-shadow: inset 0 0 0 1px rgb(255 255 255 / .1); color: #d6dbe4; font: 600 max(9px, calc(10 * var(--unit))) var(--sans); }
  .merge-picking .endpoint { opacity: 1; }
  .merge-picking .endpoint sup { background: #38321b; color: var(--color-change); }
  .pr-badges { position: absolute; left: calc(13 * var(--unit)); top: calc(var(--pr-badge-y) * var(--unit)); display: flex;
    gap: calc(5 * var(--unit)); width: max-content; max-width: calc(221 * var(--unit)); }
  .pr-badge { position: relative; gap: calc(4 * var(--unit)); min-height: calc(var(--pr-badge-height) * var(--unit));
    padding: 0 calc(3 * var(--unit)); border-radius: 2px; font: calc(10 * var(--unit)) var(--mono); }
  .node.target .node-label { color: #efdf9c; }
  .node.target .branch-arrow { color: #bdab69; }
  .node.target:is(:hover,.endpoint) .branch-arrow { color: var(--color-change); }
  .node.selected .node-label, .worktree-marker[aria-pressed="true"] { color: var(--text-strong); }
  .node.marked-arrow .branch-arrow { color: #fff; opacity: 1; }
  .node.selected:not(.branch-node) .node-dot { border-color: #fff;
    box-shadow: 0 0 0 calc(3.5 * var(--unit)) color-mix(in srgb, var(--track) 40%, transparent), 0 0 calc(18 * var(--unit)) var(--track); }
  .node.selected.published .node-dot { background-color: #fff; }

  .overview .node-label, .overview .pr-badges { display: none; }
  .overview :is(.heads,.selected,.target,.removing,.worktree-node) .node-label { display: flex; }
  .overview .branch-labels:has(:is(.heads,.selected,.target,.removing)) .node-label { display: flex; }
  .overview .branch-labels:not(:has(:is(.heads,.selected,.target,.removing))) .branch-alias { display: none; }
  .overview .pr-badges:has(.pr-badge.active) { display: flex; }
  .overview .node-dot:not(.branch-arrow) { width: calc(19 * var(--unit)); height: calc(19 * var(--unit)); margin-left: calc(-2.5 * var(--unit)); }
  .deletion-edges, .commit-row:not(.branch-labels) .node.removing .node-dot,
  .branch-labels .node.removing .node-label { animation: deletion-pulse 1.1s ease-in-out infinite; }
  .node.removing .node-label { color: var(--text-strong); }
  .node.removing .node-dot:not(.branch-arrow) {
    border-color: var(--deletion-color); outline: 1px solid var(--deletion-color); outline-offset: 2px;
  }
  @keyframes deletion-pulse { 50% { opacity: .22; } }
  @media (prefers-reduced-motion: reduce) {
    .deletion-edges, .commit-row:not(.branch-labels) .node.removing .node-dot,
    .branch-labels .node.removing .node-label { animation: none; }
  }
  .graph-tools { position: absolute; top: 15px; left: 16px; right: 16px; display: grid; justify-items: center; pointer-events: none; }
  .graph-mode { grid-area: 1 / 1; pointer-events: auto; display: flex; align-items: center; gap: 12px; padding: 8px 9px 8px 14px; background: var(--graph-panel); color: var(--text-strong); border-radius: 10px;
    box-shadow: var(--graph-panel-shadow); -webkit-backdrop-filter: blur(16px) saturate(1.5); backdrop-filter: blur(16px) saturate(1.5); }

  .graph-mode button { color: inherit; }
  .graph-mode button:hover { background: rgb(255 255 255 / .1); }
  .graph-bottom { position: absolute; bottom: 13px; left: 13px; display: grid; justify-items: start; gap: 8px; pointer-events: none; }
  .graph-navigation { display: flex; flex-wrap: wrap; gap: 6px; pointer-events: auto; }
  .worktree-form { padding: 16px 20px 20px; width: min(480px, 85vw); }
  .worktree-details { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 5px 12px; margin: 12px; overflow-wrap: anywhere; }
  .worktree-details dt { color: var(--muted); }
  .worktree-details dd { margin: 0; }
  .graph-controls, .graph-hint, .graph-bottom :global(.dropdown-trigger), .deletion-panel {
    background: var(--graph-panel); box-shadow: var(--graph-panel-shadow);
    -webkit-backdrop-filter: blur(16px) saturate(1.5); backdrop-filter: blur(16px) saturate(1.5); }
  .graph-controls { display: flex; align-items: center; gap: 2px; padding: 4px; pointer-events: auto; border-radius: 10px; }
  .graph-controls button { border-radius: 7px; }
  .graph-bottom :global(.dropdown-trigger) { border-radius: 8px; }
  .graph-bottom :global(.dropdown-trigger:hover:not(:disabled)) { background: rgb(40 44 54 / .8); }
  .graph-hint { padding: 4px 9px; border-radius: 999px; color: #9aa3b2; font-size: 11px; }
  .graph-empty { position: absolute; inset: 0; pointer-events: none; }
  .resize-panel { position: absolute; top: 2px; right: 5px; z-index: 3; }
  .graph-inspector :global(.inspector-bar), .graph-inspector :global(aside[aria-label] > header:first-child) { padding-right: 40px; }
  .graph-inspector { display: flex; flex-direction: column; position: absolute; inset: 0 0 0 auto; transition: width var(--view-duration) ease-out; background: #080808; border-left: 1px solid var(--line); }
  .deletion-panel {
    position: absolute; top: 15px; right: 14px; width: min(290px, 39%); padding: 14px;
    border-radius: 12px; box-shadow: 0 0 0 1px rgb(255 120 140 / .28), 0 12px 34px rgb(0 0 0 / .6), inset 0 1px 0 rgb(255 255 255 / .05);
  }
  .deletion-panel h2 { display: flex; align-items: center; gap: 8px; margin: 0 0 10px; font-size: 14px; }
  .deletion-branch { display: block; overflow-wrap: anywhere; font: 13px var(--mono); }
  .deletion-panel p { margin: 10px 0; font-size: 12px; line-height: 1.5; }
  .deletion-actions { justify-content: flex-end; flex-wrap: wrap; margin-top: 14px; }
</style>
