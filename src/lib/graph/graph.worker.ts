import { branchNodeKey, layoutWorkspaceGraph, parseTopology, type GraphRequest, type GraphResponse } from './graph'
import { includePullCommits, type PullGraphData } from '../github/pullRequests'

let graph: ReturnType<typeof layoutWorkspaceGraph>
let original: typeof graph
let layout: (removed?: Set<string>, removedReference?: string) => typeof graph
const send = (response: GraphResponse) => self.postMessage(response)

let workspace: Omit<Extract<GraphRequest, { kind: 'layout' }>, 'data' | 'kind'>
let local: ReturnType<typeof parseTopology>
let missing = new Map<string, { oid: string; parents: string[] }>()

function rebuild(pulls?: PullGraphData) {
  const { branches, worktreeHeads, head, headReference, defaultBranchTips, changesParents } = workspace
  const localTips = [...worktreeHeads]
  const remoteTips: string[] = []
  for (const branch of branches) (branch.remote ? remoteTips : localTips).push(branch.oid)
  const combined = pulls ? includePullCommits(local, pulls.commits) : null
  const topology = combined?.topology ?? local
  missing = combined?.missing ?? new Map()
  layout = (removed, removedReference) =>
    layoutWorkspaceGraph(topology, localTips, remoteTips, head, defaultBranchTips, changesParents, removed,
      pulls?.relations, { branches, headReference, removedReference })
  graph = original = layout()
  send({ kind: 'ready', size: graph.size, empty: !topology.length && changesParents === undefined })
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
    const view = graph.view(data.bounds)
    for (const node of view.nodes) {
      if (node.oid && missing.has(node.oid)) node.githubOnly = true
    }
    send({ kind: 'view', id: data.id, view })
  } else if (data.kind === 'deletion') {
    graph = layout(new Set(data.removed), data.reference)
    send({ kind: 'deletion', id: data.id, bounds: graph.deletionBounds(branchNodeKey(data.reference)) })
  } else if (data.kind === 'clear_deletion') {
    graph = original
  } else {
    const node = graph.locate(data.key)
    send({ kind: 'locate', id: data.id, point: node && { x: node.x, y: node.y } })
  }
}
