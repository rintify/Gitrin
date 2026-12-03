import { branchNodeKey, graphNodeKey, layoutWorkspaceGraph, parseTopology, type GraphRequest, type GraphResponse } from './graph'
import { includePullCommits, type PullGraphData } from '../github/pullRequests'

let graph: ReturnType<typeof layoutWorkspaceGraph>
let original: typeof graph
let layout: (removed?: Set<string>, removedReference?: string) => typeof graph
const send = (response: GraphResponse) => self.postMessage(response)

let workspace: Omit<Extract<GraphRequest, { kind: 'layout' }>, 'data' | 'kind'>
let local: ReturnType<typeof parseTopology>
let missing = new Map<string, { oid: string; parents: string[] }>()

function rebuild(pulls?: PullGraphData) {
  const { branches, defaultBranchTips, changes, heads, openedFolds } = workspace
  const remoteTips = branches.filter(branch => branch.remote).map(branch => branch.oid)
  const combined = pulls ? includePullCommits(local, pulls.commits) : null
  const topology = combined?.topology ?? local
  missing = combined?.missing ?? new Map()
  const pinned = new Set([...heads, ...(pulls?.anchors ?? [])])
  layout = (removed, removedReference) =>
    layoutWorkspaceGraph(topology, remoteTips, defaultBranchTips, changes, branches, removed,
      pulls?.relations, removedReference, {
        pinned, githubOnly: missing, shownForDeletion: removed,
        opened: original?.expandedFolds().map(fold => fold.id) ?? openedFolds,
      })
  graph = original = layout()
  send({ kind: 'ready', size: graph.size, empty: !topology.length && !changes.length })
}

self.onmessage = ({ data }: MessageEvent<GraphRequest>) => {
  if (data.kind === 'layout') {
    const { kind, data: bytes, ...options } = data
    workspace = options
    local = parseTopology(new TextDecoder().decode(bytes))
    rebuild()
  } else if (data.kind === 'pulls') {
    rebuild(data.data)
  } else if (data.kind === 'view') {
    const { bounds, action } = data
    let shiftY = 0
    let pushedNodes: Map<string, number> | undefined
    if (action && 'openFold' in action) {
      const before = graph.view(bounds).nodes
      if (graph.openFold(action.openFold)) {
        pushedNodes = new Map()
        for (const node of before) {
          if (node.fold) continue
          const key = graphNodeKey(node)
          const after = graph.locate(key)
          if (after && after.y > node.y) pushedNodes.set(key, after.y)
        }
      }
    }
    if (action && 'closeFolds' in action) shiftY = graph.closeFolds(action.closeFolds, action.anchorY)
    if (action && 'clearDeletion' in action && graph !== original) {
      const { anchorY } = action
      shiftY = original.projectY(graph.unprojectY(anchorY)) - anchorY
      graph = original
    }
    const view = graph.view({ ...bounds, top: bounds.top + shiftY, bottom: bounds.bottom + shiftY })
    for (const node of view.nodes) {
      if (node.oid && missing.has(node.oid)) node.githubOnly = true
    }
    send({ kind: 'view', id: data.id, view, size: graph.size, expandedFolds: graph.expandedFolds(), shiftY, pushedNodes })
  } else if (data.kind === 'deletion') {
    graph = layout(new Set(data.removed), data.reference)
    send({ kind: 'deletion', id: data.id, bounds: graph.deletionBounds(branchNodeKey(data.reference)) })
  } else {
    const { point, expanded } = graph.reveal(data.key)
    send({ kind: 'locate', id: data.id, point: point && { x: point.x, y: point.y }, expanded })
  }
}
