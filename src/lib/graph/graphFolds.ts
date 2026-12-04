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

interface FoldRange { first: GraphNode; last: GraphNode; count: number }
interface Fold { id: string; middle: number[]; open: boolean; range?: FoldRange }

interface RowCut { start: number; end: number; removedBefore: number }

export const graphFoldKey = (id: string) => 'fold:' + id

export function createGraphFolds(nodes: GraphNode[], parents: number[][], trackOf: Int32Array,
  depth: Uint32Array, rows: Float64Array, connectorRows: Set<number>, options: GraphFoldOptions) {
  const keep = 4
  const minimum = 12
  const children = new Uint32Array(nodes.length)
  const pinned = new Uint8Array(nodes.length)
  const occupied = new Uint32Array(rows.length)
  const potentiallyHidden = new Uint32Array(rows.length)
  const removable = new Uint8Array(rows.length)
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
  function add(middle: number[]) {
    // Keep the ID stable when another fold changes the marker's position.
    const id = nodes[middle[0]].oid!
    const fold: Fold = { id, middle, open: false }
    byId.set(id, fold)
    for (const index of middle) byNode.set(nodes[index], fold)
    countCandidates(fold, 1)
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

  function countCandidates(fold: Fold, change: number) {
    // Count every row that could be freed. The first candidate can only hold the marker.
    for (let index = 1; index < fold.middle.length; index++) potentiallyHidden[depth[fold.middle[index]]] += change
  }

  let cuts: RowCut[] = []
  function updateCuts() {
    cuts = []
    let removedBefore = 0
    for (let row = 0; row < rows.length; row++) {
      const canRemove = potentiallyHidden[row] > 0 && occupied[row] === potentiallyHidden[row] && !connectorRows.has(row)
      removable[row] = Number(canRemove)
      if (!canRemove) continue
      const start = rows[row] - rowPitch / 2
      const end = start + rowPitch
      const previous = cuts.at(-1)
      if (previous?.end === start) previous.end = end
      else cuts.push({ start, end, removedBefore })
      removedBefore += rowPitch
    }
    for (const fold of byId.values()) {
      if (fold.open) continue
      const { middle } = fold
      const first = middle.findIndex(index => removable[depth[index]] !== 0)
      if (first === -1) {
        fold.range = undefined
        continue
      }
      let last = middle.length - 1
      while (!removable[depth[middle[last]]]) last--
      // One marker just before the first cut is enough to keep every removable row.
      const marker = first - 1
      fold.range = { first: nodes[middle[marker]], last: nodes[middle[last]], count: last - marker + 1 }
    }
  }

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

  const expanded = new Map<Fold, FoldRange>()
  function markOpen(fold: Fold, range: FoldRange) {
    fold.open = true
    expanded.set(fold, range)
    countCandidates(fold, -1)
  }
  if (byId.size) {
    updateCuts()
    const opened = new Set(options.opened)
    const shown = options.shownForDeletion
    for (const fold of byId.values()) {
      const { range } = fold
      if (range && (opened.has(fold.id) || (shown && fold.middle.some(index =>
        inRange(nodes[index], range) && shown.has(nodes[index].oid!))))) markOpen(fold, range)
    }
    if (expanded.size) updateCuts()
  }

  function inRange(node: GraphNode, range: FoldRange) {
    return node.y >= range.first.y && node.y <= range.last.y
  }

  function forNode(node: GraphNode) {
    const fold = byNode.get(node)
    return fold?.range && inRange(node, fold.range) ? fold : undefined
  }

  function open(id: string) {
    const fold = byId.get(id)
    if (!fold?.range || fold.open) return false
    markOpen(fold, fold.range)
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
      countCandidates(fold, 1)
      changed = true
    }
    if (changed) updateCuts()
    return changed
  }

  return {
    forNode, project, unproject, open, close,
    hasFolds: () => byId.size > 0,
    hasCuts: () => cuts.length > 0,
    isCutRow: (row: number) => !!removable[row],
    expanded: (): ExpandedFold[] => Array.from(expanded, ([{ id }, { first, last }]) =>
      ({ id, x: first.x, top: project(first.y), bottom: project(last.y) })),
  }
}
