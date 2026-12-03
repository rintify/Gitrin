import type { GraphNode } from './graph.ts'
import { atOrBelow, rowPitch } from './graphViewport.ts'

export interface GraphFoldOptions {
  pinned: ReadonlySet<string>
  githubOnly?: ReadonlyMap<string, unknown>
  opened?: readonly string[]
  shownForDeletion?: ReadonlySet<string>
}

export interface ExpandedFold {
  id: string; x: number; top: number; bottom: number
}

interface Fold {
  id: string; first: GraphNode; last: GraphNode; middle: number[]; open: boolean
}

interface RowCut { start: number; end: number; removedBefore: number }

export const graphFoldKey = (id: string) => 'fold:' + id

export function createGraphFolds(nodes: GraphNode[], parents: number[][], trackOf: Int32Array,
  depth: Uint32Array, rows: Float64Array, connectorRows: Set<number>, options: GraphFoldOptions) {
  const keep = 4
  const minimum = 12
  const children = new Uint32Array(nodes.length)
  const pinned = new Uint8Array(nodes.length)
  const occupied = new Uint32Array(rows.length)
  const hidden = new Uint32Array(rows.length)
  for (const [index, node] of nodes.entries()) {
    occupied[depth[index]]++
    if (node.oid && options.pinned.has(node.oid)) pinned[index] = 1
    for (const parent of parents[index]) {
      if (parent < 0) continue
      if (node.oid) children[parent]++
      else pinned[parent] = 1
    }
  }

  const eligible = (index: number) => nodes[index].oid && parents[index].length <= 1 && children[index] <= 1
  const visited = new Uint8Array(nodes.length)
  const byNode = new Map<GraphNode, Fold>()
  const byId = new Map<string, Fold>()
  const opened = new Set(options.opened)
  function add(middle: number[]) {
    const first = nodes[middle[0]]
    const last = nodes[middle.at(-1)!]
    const id = first.oid!
    const open = middle.some(index => opened.has(nodes[index].oid!) || options.shownForDeletion?.has(nodes[index].oid!))
    const fold: Fold = { id, first, last, middle, open }
    byId.set(id, fold)
    for (const index of middle) byNode.set(nodes[index], fold)
    if (!open) countHidden(fold, 1)
  }

  // A ref or worktree can end both neighboring stretches while staying visible.
  for (let start = 0; start < nodes.length; start++) {
    if (visited[start] || !eligible(start)) continue
    let segment: number[] = []
    for (let index = start; ; ) {
      visited[index] = 1
      segment.push(index)
      const parent = parents[index][0] ?? -1
      const continues = parent >= 0 && eligible(parent) && trackOf[index] === trackOf[parent]
        && nodes[index].remote === nodes[parent].remote
        && options.githubOnly?.has(nodes[index].oid!) === options.githubOnly?.has(nodes[parent].oid!)
      if (!continues || (segment.length > 1 && pinned[index])) {
        if (segment.length >= minimum) add(segment.slice(keep, -keep))
        if (!continues) break
        segment = [index]
      }
      index = parent
    }
  }

  function countHidden(fold: Fold, change: number) {
    // The first hidden commit is replaced by the marker on the same row.
    for (let index = 1; index < fold.middle.length; index++) hidden[depth[fold.middle[index]]] += change
  }

  let cuts: RowCut[] = []
  function updateCuts() {
    cuts = []
    let removedBefore = 0
    for (let row = 0; row < rows.length; row++) {
      if (!hidden[row] || occupied[row] !== hidden[row] || connectorRows.has(row)) continue
      const start = rows[row] - rowPitch / 2
      const end = start + rowPitch
      const previous = cuts.at(-1)
      if (previous?.end === start) previous.end = end
      else cuts.push({ start, end, removedBefore })
      removedBefore += rowPitch
    }
  }
  if (byId.size) updateCuts()

  function project(y: number) {
    const cut = cuts[atOrBelow(cuts, y, cut => cut.end)]
    if (cut) return y - cut.removedBefore - Math.max(0, y - cut.start)
    const last = cuts.at(-1)
    return last ? y - last.removedBefore - (last.end - last.start) : y
  }

  function unproject(y: number, upper = false) {
    const index = atOrBelow(cuts, y, cut => cut.start - cut.removedBefore)
    const cut = cuts[index]
    if (upper && cut && y === cut.start - cut.removedBefore) return cut.end
    const previous = cuts[index - 1]
    return previous ? y + previous.removedBefore + (previous.end - previous.start) : y
  }

  const expanded = new Set([...byId.values()].filter(fold => fold.open))
  function open(id: string) {
    const fold = byId.get(id)
    if (!fold || fold.open) return false
    fold.open = true
    expanded.add(fold)
    countHidden(fold, -1)
    updateCuts()
    return true
  }

  function close(ids: string[]) {
    let changed = false
    for (const id of ids) {
      const fold = byId.get(id)
      if (!fold?.open) continue
      fold.open = false
      expanded.delete(fold)
      countHidden(fold, 1)
      changed = true
    }
    if (changed) updateCuts()
  }

  return {
    byNode, project, unproject, open, close,
    expanded: (): ExpandedFold[] => Array.from(expanded, fold =>
      ({ id: fold.id, x: fold.first.x, top: project(fold.first.y), bottom: project(fold.last.y) })),
  }
}
