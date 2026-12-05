import { MinHeap } from './minHeap.ts'
import { atOrBelow, branchLabelPitch, graphOrigin, lanePitch, rowPitch, type Point } from './graphViewport.ts'
import { createGraphFolds, graphFoldKey, type ExpandedFold, type GraphFoldOptions } from './graphFolds.ts'
import type { PullGraphData, PullMerge } from '../github/pullRequests.ts'
import type { Branch, DefaultBranchTips, WorktreeChanges } from '../api.ts'

export interface TopologyNode { oid: string; parents: string[] }
export type GraphBranch = Pick<Branch, 'reference' | 'oid' | 'name' | 'remote'> & Partial<Pick<Branch, 'upstream'>>
export type GraphNode = {
  x: number; y: number; color: number; remote: boolean; parents: number
  dimmed?: boolean; githubOnly?: boolean; incomingLeft?: boolean; incomingRight?: boolean
  changesPath?: string
  fold?: { id: string; count: number }
  foldedIn?: string
} & ({ oid: string | null; branch?: undefined; branchAliases?: undefined }
  | { oid: null; branch: GraphBranch; branchAliases?: GraphBranch[] })

export const branchNodeKey = (reference: string) => 'branch:' + reference
export const changesNodeKey = (path: string) => 'changes:' + path
export const graphNodeKey = ({ oid, branch, changesPath, fold }: GraphNode) =>
  fold ? graphFoldKey(fold.id) : branch ? branchNodeKey(branch.reference) : changesPath !== undefined ? changesNodeKey(changesPath) : oid ?? ''

export const graphNodeHasKey = (node: GraphNode, key: string) =>
  graphNodeKey(node) === key || !!node.branchAliases?.some(branch => branchNodeKey(branch.reference) === key)

export function checkoutNodeKey(branch: string | null, head: string | null, refs: ReadonlyMap<string, GraphBranch>) {
  return branch && head && refs.get(branch)?.oid === head ? branchNodeKey(branch) : head
}

export type GraphChanges = Pick<WorktreeChanges, 'path' | 'branch' | 'head' | 'mergeHeads'>

interface VirtualNodes {
  branches: GraphBranch[]
  changes: { path: string; parents: string[] }[]
  removedReference?: string
}
export interface GraphStroke {
  id: string
  x1: number; y1: number; x2: number; y2: number
  color: number; dimmed?: boolean; fromColor?: number; arrow?: boolean; doubleArrow?: boolean; dashed?: boolean; controls?: [Point, Point]
  removing?: boolean
}
export interface GraphBounds { left: number; top: number; right: number; bottom: number }
export interface GraphView { nodes: GraphNode[]; strokes: GraphStroke[] }
export type GraphViewAction = { openFold: string } | { closeFolds: string[]; anchorY: number }
  | { clearDeletion: true; anchorY: number }

export type GraphRequest =
  | { kind: 'layout'; data: ArrayBuffer; branches: GraphBranch[]; defaultBranchTips: DefaultBranchTips | null; changes: GraphChanges[]; heads: string[]; openedFolds: string[] }
  | { kind: 'pulls'; data: PullGraphData }
  | { kind: 'view'; id: number; bounds: GraphBounds; action?: GraphViewAction }
  | { kind: 'locate'; id: number; key: string }
  | { kind: 'deletion'; id: number; reference: string; removed: string[] }

export type GraphResponse =
  | { kind: 'ready'; size: Point; empty: boolean }
  | { kind: 'view'; id: number; view: GraphView; size: Point; expandedFolds: ExpandedFold[]; shiftY: number; pushedNodes?: Map<string, number> }
  | { kind: 'locate'; id: number; point?: Point; expanded: boolean }
  | { kind: 'deletion'; id: number; bounds?: GraphBounds & { tip: Point } }

interface LaneSpan { color: number; lane: number; start: number; end: number }
interface Track extends LaneSpan { top: number; bottom: number }
interface Route { child: number; parent: number }
interface TrackConnector { row: number; a: Track; b: Track }
interface TrackConnection { row: number; other: Track; dimmed: boolean }
interface StrokeRange { stroke: GraphStroke; max: number; left?: StrokeRange; right?: StrokeRange }

export function parseTopology(text: string): TopologyNode[] {
  const lines = text.split('\n')
  if (lines.at(-1) === '') lines.pop()
  return lines.map(line => {
    const [oid, ...parents] = line.split(' ')
    return { oid, parents }
  })
}

const hueStep = 137.508
const branchHue = (color: number) => (211 + color * hueStep) % 360

export function graphColor(color: number) {
  return 'hsl(' + branchHue(color) + ' 88% 66%)'
}

function layoutLanes(tracks: LaneSpan[]) {
  const occupied = new MinHeap<LaneSpan>(track => track.end)
  const free = new MinHeap<number>(lane => lane)
  let lanes = tracks.length ? 1 : 0
  for (const track of tracks.slice(1).sort((a, b) => a.start - b.start || a.color - b.color)) {
    while (occupied.peek()?.end < track.start) free.push(occupied.pop().lane)
    track.lane = free.peek() === undefined ? lanes++ : free.pop()
    occupied.push(track)
  }
  return lanes
}

function trackConnections(tracks: Track[], depth: Uint32Array, trackOf: Int32Array,
  forks: Map<number, Route[]>, merges: Map<number, Route[]>, dimmedBranches: Set<number>,
  fullOpacityHeads: number[]) {
  const top = fullOpacityHeads.map(index => depth[index])
  const bottom = tracks.map(track => depth[track.bottom])
  const forkDimmed = ({ child }: Route) => dimmedBranches.has(child)
  for (const [row, routes] of forks) {
    for (const route of routes) {
      const source = trackOf[route.parent]
      if (!forkDimmed(route)) top[source] = Math.min(top[source], row - .5)
    }
  }
  for (const [row, routes] of merges) {
    for (const { parent } of routes) {
      const source = trackOf[parent]
      top[source] = Math.min(top[source], row)
    }
  }
  // A merge is dimmed when full-opacity history already continues above it.
  function mergeDimmed({ child, parent }: Route) {
    const source = trackOf[parent]
    return top[source] < depth[child] || depth[fullOpacityHeads[source]] <= depth[child]
  }
  const horizontals: TrackConnector[] = []
  const connections = tracks.map(() => [] as TrackConnection[])
  for (const rows of [forks, merges]) {
    for (const [row, routes] of rows) {
      const isFork = rows === forks
      const crossingRow = isFork ? row - .5 : row
      for (const route of routes) {
        const { child, parent } = route
        const a = tracks[trackOf[child]]
        const b = tracks[trackOf[parent]]
        const dimmed = isFork ? forkDimmed(route) : mergeDimmed(route)
        if (!dimmed) {
          horizontals.push({ row: crossingRow, a, b })
          bottom[a.color] = Math.max(bottom[a.color], crossingRow)
        }
        connections[a.color].push({ other: b, row: crossingRow, dimmed })
        connections[b.color].push({ other: a, row: crossingRow, dimmed })
      }
    }
  }
  horizontals.sort((a, b) => a.row - b.row)
  return { top, bottom, connections, horizontals, forkDimmed, mergeDimmed }
}

// An adjacent column swap only changes crossings at connectors ending in those
// two columns. Compare disjoint pairs in alternating passes to bound layout time.
function reduceLaneCrossings(tracks: Track[], laneCount: number, origin: Set<number>,
  routing: ReturnType<typeof trackConnections>, scope: 'columns' | 'overlapping tracks') {
  if (laneCount < 3) return
  const local = scope === 'overlapping tracks'
  const { top, bottom, connections, horizontals } = routing
  const columns = Array.from({ length: laneCount }, () => [] as Track[])
  for (const track of tracks) columns[track.lane].push(track)
  for (const column of columns) column.sort((a, b) => a.start - b.start)
  function crossingChange(column: Track[], neighbor: Track[], direction: number) {
    let change = 0
    for (const track of column) {
      for (const { other, row, dimmed } of connections[track.color]) {
        if (dimmed || other.lane === neighbor[0].lane) continue
        const rail = neighbor[atOrBelow(neighbor, row, item => bottom[item.color])]
        if (rail && top[rail.color] < row && row < bottom[rail.color]) {
          change += direction * Math.sign(other.lane - track.lane) > 0 ? -1 : 1
        }
      }
    }
    return change
  }
  const originCount = (column: Track[]) => column.reduce((sum, track) => sum + Number(origin.has(track.color)), 0)
  function swap(left: Track[], right: Track[], lane: number) {
    if (!left.length || !right.length) return false
    const change = crossingChange(left, right, 1) + crossingChange(right, left, -1)
    if (change > 0 || (change === 0 && (local || originCount(left) >= originCount(right)))) return false
    for (const track of right) track.lane = lane
    for (const track of left) track.lane = lane + 1
    return true
  }

  let idle = 0
  for (let pass = 0; pass < 16 && idle < 2; pass++) {
    let moved = false
    // Column zero is reserved for the primary first-parent history.
    for (let i = 1 + pass % 2; i + 1 < laneCount; i += 2) {
      const left = columns[i]
      const right = columns[i + 1]
      if (!local) {
        if (swap(left, right, i)) {
          columns[i] = right
          columns[i + 1] = left
          moved = true
        }
        continue
      }
      // After compaction the same pair of lanes can serve many unrelated
      // merges. Only spans overlapping in height must move together.
      const ordered = left.concat(right).sort((a, b) => a.start - b.start)
      let changed = false
      for (let start = 0; start < ordered.length;) {
        let end = start + 1
        let bottom = ordered[start].end
        while (end < ordered.length && ordered[end].start <= bottom) {
          bottom = Math.max(bottom, ordered[end++].end)
        }
        if (end > start + 1) {
          const group = ordered.slice(start, end)
          if (swap(group.filter(t => t.lane === i), group.filter(t => t.lane !== i), i)) changed = true
        }
        start = end
      }
      if (changed) {
        columns[i] = ordered.filter(track => track.lane === i)
        columns[i + 1] = ordered.filter(track => track.lane === i + 1)
        moved = true
      }
    }
    idle = moved ? 0 : idle + 1
  }
  if (local) relocateCrossingTracks(tracks, columns, top, bottom, connections, horizontals)
}

function relocateCrossingTracks(tracks: Track[], columns: Track[][], top: number[], bottom: number[],
  connections: TrackConnection[][], horizontals: TrackConnector[]) {
  const laneCount = columns.length
  // Look beyond occupied neighbors: a free lane on the other side of a rail
  // can avoid two crossings even when neither adjacent swap helps.
  let budget = 64 * (tracks.length + horizontals.length)
  for (const track of tracks.slice(1)) {
    const first = atOrBelow(horizontals, top[track.color], edge => edge.row)
    const last = atOrBelow(horizontals, bottom[track.color], edge => edge.row)
    const work = last - first + laneCount * (1 + connections[track.color].length)
    if (work > budget) continue
    budget -= work
    const scores = new Int32Array(laneCount + 1)
    const lengths = new Float64Array(laneCount)
    // Each independent connector crosses any rail strictly between its ends.
    for (let i = first; i < last; i++) {
      const { row, a, b } = horizontals[i]
      if (a === track || b === track || row <= top[track.color]) continue
      const lo = Math.min(a.lane, b.lane), hi = Math.max(a.lane, b.lane)
      if (lo < hi) {
        scores[lo + 1]++
        scores[hi]--
      }
    }
    for (let lane = 1; lane < laneCount; lane++) scores[lane] += scores[lane - 1]
    // Add crossings on the connectors whose endpoint would move with the rail.
    for (const edge of connections[track.color]) {
      const source = edge.other.lane
      for (const direction of [-1, 1]) {
        let crossings = 0
        for (let lane = source + direction; lane >= 1 && lane < laneCount; lane += direction) {
          lengths[lane] += Math.abs(lane - source)
          if (edge.dimmed) continue
          scores[lane] += crossings
          const column = columns[lane]
          const rail = column[atOrBelow(column, edge.row, t => bottom[t.color])]
          if (rail && rail !== track && top[rail.color] < edge.row && edge.row < bottom[rail.color]) crossings++
        }
      }
    }
    let best = track.lane
    for (let lane = 1; lane < laneCount; lane++) {
      if (scores[lane] > scores[best] || (scores[lane] === scores[best] && lengths[lane] >= lengths[best])) continue
      const column = columns[lane]
      const overlap = column[atOrBelow(column, track.start, other => other.end)]
      if (!overlap || overlap.start > track.end) best = lane
    }
    if (best !== track.lane) {
      const previous = columns[track.lane]
      previous.splice(atOrBelow(previous, track.start, other => other.start), 1)
      track.lane = best
      const column = columns[best]
      column.splice(atOrBelow(column, track.start, other => other.start), 0, track)
    }
  }
}

// Keep occupied stretches in place and fill each gap with whole tracks from
// the other columns. The minimum end in each subtree rules out tracks too long
// for the gap without scanning every remaining branch.
function compactLanes(tracks: Track[], laneCount: number, forkChildren?: Map<Track, Track[]>) {
  const pending = tracks.slice(1).sort((a, b) => a.start - b.start || a.lane - b.lane)
  const columns = Array.from({ length: laneCount }, () => [] as Track[])
  let width = 1
  while (width < pending.length) width *= 2
  const ends = new Float64Array(width * 2).fill(Infinity)
  const positions = new Int32Array(tracks.length)
  for (const [index, track] of pending.entries()) {
    positions[track.color] = width + index
    if (!forkChildren) ends[width + index] = track.end
    columns[track.lane].push(track)
  }
  for (let i = width - 1; i > 0; i--) ends[i] = Math.min(ends[i * 2], ends[i * 2 + 1])

  function setAvailable(track: Track, available: boolean) {
    let i = positions[track.color]
    const end = available ? track.end : Infinity
    if (ends[i] === end) return
    ends[i] = end
    while (i > 1) {
      i >>= 1
      ends[i] = Math.min(ends[i * 2], ends[i * 2 + 1])
    }
  }

  function place(track: Track, lane: number) {
    track.lane = lane
    setAvailable(track, false)
    // During the right-to-left pass, only branches to the left of this
    // finalized fork source may approach it. Their spans include the fork.
    for (const child of forkChildren?.get(track) ?? []) {
      if (child.color !== 0 && child.lane < lane - 1) setAvailable(child, true)
    }
  }

  function firstFit(i: number, left: number, right: number, first: number, limit: number): Track | undefined {
    if (right < first || ends[i] >= limit) return
    if (left === right) return pending[left]
    const mid = (left + right) >>> 1
    return firstFit(i * 2, left, mid, first, limit) ?? firstFit(i * 2 + 1, mid + 1, right, first, limit)
  }

  let used = 1
  for (let step = 1; step < laneCount; step++) {
    const lane = forkChildren ? laneCount - step : step
    const anchors = columns[lane].filter(track => track.lane === lane)
    for (const anchor of anchors) place(anchor, lane)
    let start = -Infinity
    for (let i = 0; i <= anchors.length; i++) {
      const limit = anchors[i]?.start ?? Infinity
      let first = atOrBelow(pending, start, track => track.start)
      let track = firstFit(1, 0, width - 1, first, limit)
      while (track) {
        place(track, lane)
        used = Math.max(used, lane + 1)
        first = atOrBelow(pending, track.end + .5, item => item.start)
        track = firstFit(1, 0, width - 1, first, limit)
      }
      if (i < anchors.length) {
        used = Math.max(used, lane + 1)
        start = anchors[i].end + .5
      }
    }
  }
  return used
}

export const mergeArrowHalfHeight = 7
const topOf = ({ y1, y2, controls, arrow }: GraphStroke) =>
  Math.min(y1, y2, controls?.[0].y ?? y1, controls?.[1].y ?? y2) - (arrow ? mergeArrowHalfHeight : 0)
const bottomOf = ({ y1, y2, controls, arrow }: GraphStroke) =>
  Math.max(y1, y2, controls?.[0].y ?? y1, controls?.[1].y ?? y2) + (arrow ? mergeArrowHalfHeight : 0)

function strokeIndex(strokes: GraphStroke[], start = 0, end = strokes.length): StrokeRange | undefined {
  if (start >= end) return
  const mid = (start + end) >>> 1
  const left = strokeIndex(strokes, start, mid)
  const right = strokeIndex(strokes, mid + 1, end)
  const stroke = strokes[mid]
  return { stroke, left, right, max: Math.max(bottomOf(stroke), left?.max ?? 0, right?.max ?? 0) }
}

function visibleStrokes(index: StrokeRange | undefined, bounds: GraphBounds, strokes: GraphStroke[]) {
  if (!index || index.max < bounds.top) return
  visibleStrokes(index.left, bounds, strokes)
  const { stroke } = index
  if (topOf(stroke) > bounds.bottom) return
  if (bottomOf(stroke) >= bounds.top && Math.min(stroke.x1, stroke.x2) <= bounds.right
    && Math.max(stroke.x1, stroke.x2) >= bounds.left) strokes.push(stroke)
  visibleStrokes(index.right, bounds, strokes)
}

// Measured in graph coordinates so clearance scales with the nodes during zoom.
const lineSpacing = 60
const forkOffset = 36
const radius = 22
const tangent = radius * 0.552285 // cubic approximation of a quarter circle
const laneX = (lane: number) => graphOrigin.x + lane * lanePitch

function placeRows(parents: number[][], trackOf: Int32Array, changes: Set<number>,
  namedTracks: Set<number>, branchAt: Map<number, number>) {
  const depth = new Uint32Array(parents.length)
  let maxDepth = 0
  // Place a merge between its source and the next commit on an established
  // branch. This keeps the source's column straight and its arrow unobstructed.
  const continuation = new Int32Array(parents.length).fill(-1)
  const integrated = new Uint8Array(parents.length)
  const childCount = new Uint32Array(parents.length)
  for (let child = 0; child < parents.length; child++) {
    parents[child].forEach((parent, order) => {
      if (parent < 0) return
      childCount[parent]++
      if (order === 0 && !changes.has(child) && trackOf[child] === trackOf[parent]) continuation[parent] = child
      if (order > 0 || integrated[child] || trackOf[child] === 0) integrated[parent] = 1
    })
  }
  const mergesBelow = new Map<number, number[]>()
  const waiting = new Uint32Array(parents.length)
  const fromMain = new Uint8Array(parents.length)
  for (let merge = 0; merge < parents.length; merge++) {
    for (const parent of parents[merge].slice(1)) {
      const next = continuation[parent]
      if (next === undefined || next < 0) continue
      // Keep a named continuation straight unless another ref still names its source.
      const ref = branchAt.get(parent)
      const namedContinuation = namedTracks.has(trackOf[next]) && (ref === undefined || ref === next)
      if (trackOf[next] !== 0 && !integrated[next] && !namedContinuation) continue
      const merges = mergesBelow.get(next) ?? []
      merges.push(merge)
      mergesBelow.set(next, merges)
      waiting[merge]++
      if (trackOf[next] === 0) fromMain[merge] = 1
    }
  }
  const rowOrder: number[] = []
  const position = new Int32Array(parents.length).fill(-1)
  const ready: number[] = []
  const deferred = new MinHeap<number>(index => fromMain[index] * parents.length + index)
  function enqueue(index: number) {
    if (waiting[index]) deferred.push(index)
    else ready.push(index)
  }
  for (let index = 0; index < parents.length; index++) {
    if (!childCount[index]) enqueue(index)
  }
  for (let count = 0; count < parents.length; count++) {
    // A real ancestry dependency can contradict the preferred row order.
    // In that case release a ready commit and let the track split below.
    let index = ready.pop()
    if (index === undefined) {
      do { index = deferred.pop() } while (position[index] !== -1)
    }
    position[index] = rowOrder.length
    rowOrder.push(index)
    maxDepth = Math.max(maxDepth, depth[index])
    const row = depth[index] + 1
    for (const parent of parents[index]) {
      if (parent < 0) continue
      depth[parent] = Math.max(depth[parent], row)
      childCount[parent]--
      if (childCount[parent] === 0) enqueue(parent)
    }
    for (const merge of mergesBelow.get(index) ?? []) {
      if (position[merge] !== -1) continue
      depth[merge] = Math.max(depth[merge], row)
      waiting[merge]--
      if (waiting[merge] === 0 && childCount[merge] === 0) ready.push(merge)
    }
  }
  // Bring short side branches down to their fork while keeping the first track in place.
  for (let row = parents.length - 1; row >= 0; row--) {
    const index = rowOrder[row]
    if (trackOf[index] === 0) continue
    let latest = Infinity
    for (const parent of parents[index]) {
      if (parent !== -1) latest = Math.min(latest, depth[parent] - 1)
    }
    for (const merge of mergesBelow.get(index) ?? []) {
      if (position[index] < position[merge]) latest = Math.min(latest, depth[merge] - 1)
    }
    if (Number.isFinite(latest)) depth[index] = latest
  }
  return { depth, maxDepth }
}

/**
 * Finds forks that may leave their source at the height of the source's own
 * merge connector: the source's continuation, if any, sits above that merge,
 * and the child can sit above the merge row with its own children above it.
 * Returns the merge row for each such child. Depths are not changed here.
 */
function forkMergeRows(parents: number[][], trackOf: Int32Array, depth: Uint32Array) {
  const count = parents.length
  const mergeRow = new Int32Array(count).fill(-1)
  const continuationRow = new Int32Array(count).fill(-1)
  const lowestChild = new Int32Array(count).fill(-1)
  for (let child = 0; child < count; child++) {
    parents[child].forEach((parent, order) => {
      if (parent < 0) return
      lowestChild[parent] = Math.max(lowestChild[parent], depth[child])
      if (order > 0) mergeRow[parent] = Math.max(mergeRow[parent], depth[child])
      else if (trackOf[child] === trackOf[parent]) continuationRow[parent] = depth[child]
    })
  }
  const aligned = new Map<number, number>()
  for (let child = 0; child < count; child++) {
    if (parents[child].length !== 1) continue
    const parent = parents[child][0]
    if (parent < 0 || trackOf[child] === trackOf[parent]) continue
    const row = mergeRow[parent]
    if (row < 1 || continuationRow[parent] >= row) continue
    if (depth[child] >= row && lowestChild[child] >= row - 1) continue
    aligned.set(child, row)
  }
  return aligned
}

function projectStroke(stroke: GraphStroke, project: (y: number) => number): GraphStroke[] {
  const y1 = project(stroke.y1)
  const y2 = project(stroke.y2)
  if (y1 === y2 && stroke.x1 === stroke.x2) return []
  if (stroke.controls) {
    const [a, b] = stroke.controls
    const ay = project(a.y)
    const by = project(b.y)
    if (ay !== a.y || by !== b.y) return [{ ...stroke, y1, y2, controls: [{ ...a, y: ay }, { ...b, y: by }] }]
  }
  return [y1 === stroke.y1 && y2 === stroke.y2 ? stroke : { ...stroke, y1, y2 }]
}

function spaceLinearCommits(nodes: GraphNode[], rows: Float64Array, depth: Uint32Array | undefined, parents: number[][],
  tracks: Track[], synthetic: Set<number>, forks: Map<number, Route[]>, merges: Map<number, Route[]>,
  connectorIndex: StrokeRange | undefined, protectedRows?: Set<number>, anchored?: Set<number>) {
  const children = new Uint32Array(nodes.length)
  for (const list of parents) {
    for (const parent of list) {
      if (parent >= 0) children[parent]++
    }
  }
  const fixed = new Set(synthetic)
  for (const index of synthetic) {
    const [parent] = parents[index]
    if (parent >= 0) fixed.add(parent)
  }
  const siblingRows = new Map<number, Set<number>>()
  for (const routes of forks.values()) {
    for (const { child, parent } of routes) {
      fixed.add(child)
      fixed.add(parent)
      let rows = siblingRows.get(parent)
      if (!rows) siblingRows.set(parent, rows = new Set())
      rows.add(nodes[child].y)
    }
  }
  for (const routes of merges.values()) {
    for (const { child, parent } of routes) {
      fixed.add(child)
      fixed.add(parent)
    }
  }

  const nodeHalfHeight = 14
  const run: number[] = []
  const obstacles: GraphStroke[] = []
  const gridRows: number[] = []
  const rowAt = (y: number) => atOrBelow(rows, y, value => value)
  function nearestRow(y: number) {
    const next = rowAt(y)
    return next === rows.length || (next > 0 && y - rows[next - 1] <= rows[next] - y) ? next - 1 : next
  }

  function centerCommit(index: number, y: number) {
    if (y === nodes[index].y) return
    const row = nearestRow(y)
    nodes[index].y = y
    if (depth) depth[index] = row
    if (!protectedRows || rows[row] === y) return
    // A fold cut must clear the whole node even when it sits between grid rows.
    const clearance = rowPitch / 2 + nodeHalfHeight
    protectedRows.add(row)
    for (let other = rowAt(y - clearance); other < rows.length && rows[other] <= y + clearance; other++) {
      protectedRows.add(other)
    }
  }

  function alignToGrid(first: number, end: number, top: number, bottom: number, minY: number, maxY: number) {
    const count = end - first
    let from = rowAt(minY)
    const limit = rowAt(Math.floor(maxY) + 1)
    if (limit - from < count) return
    if (limit - from === count && depth && depth[run[first]] === from && depth[run[end - 1]] === limit - 1) return

    // Compare the squared gaps with the original layout to keep a grid move
    // from replacing one large interval with a larger one elsewhere.
    gridRows.length = 0
    const pitch = (bottom - top) / (count + 1)
    let originalY = top
    let alignedY = top
    let originalCost = 0
    let alignedCost = 0
    for (let item = first; item < end; item++) {
      const ideal = top + (item - first + 1) * pitch
      const row = Math.max(from, Math.min(limit - (end - item), nearestRow(ideal)))
      const currentY = nodes[run[item]].y
      originalCost += (currentY - originalY) ** 2
      alignedCost += (rows[row] - alignedY) ** 2
      originalY = currentY
      alignedY = rows[row]
      gridRows.push(row)
      from = row + 1
    }
    originalCost += (bottom - originalY) ** 2
    alignedCost += (bottom - alignedY) ** 2
    if (alignedCost >= originalCost) return
    for (const [offset, row] of gridRows.entries()) {
      const index = run[first + offset]
      nodes[index].y = rows[row]
      if (depth) depth[index] = row
    }
  }

  function spaceRun(upper: GraphNode, lower: GraphNode) {
    const firstY = upper.y + (upper.branchAliases?.length ?? 0) * branchLabelPitch
    let top = firstY
    let first = 0
    const { x } = upper
    obstacles.length = 0
    visibleStrokes(connectorIndex, { left: x - nodeHalfHeight, right: x + nodeHalfHeight, top, bottom: lower.y }, obstacles)
    for (const stroke of obstacles) {
      const bottom = topOf(stroke)
      if (bottom > top) spaceSection(bottom, nodeHalfHeight)
      top = Math.max(top, bottomOf(stroke))
      // A curve's bounding box may contain an existing node even if its stroke
      // passes to the side. Keep those nodes where the original routing put them.
      while (first < run.length && nodes[run[first]].y <= top) first++
    }
    spaceSection(lower.y, 2 * nodeHalfHeight)

    function spaceSection(bottom: number, lowerClearance: number) {
      let end = first
      while (end < run.length && nodes[run[end]].y < bottom) end++
      const count = end - first
      const minY = top + (top === firstY ? 2 : 1) * nodeHalfHeight
      const maxY = bottom - lowerClearance
      if (count && minY <= maxY) {
        if (count === 1) {
          // A lone commit can use the center even when it falls between grid rows.
          const midpoint = (top + bottom) / 2
          centerCommit(run[first], Math.max(minY, Math.min(maxY, midpoint)))
        } else alignToGrid(first, end, top, bottom, minY, maxY)
      }
      first = end
    }
  }

  for (const track of tracks) {
    let upper = track.top
    for (let index = upper; index !== track.bottom; ) {
      const parent = parents[index][0]
      if (parent === track.bottom || fixed.has(parent) || anchored?.has(parent) || parents[parent].length !== 1 || children[parent] !== 1
        || siblingRows.get(parents[parent][0])?.has(nodes[parent].y)) {
        if (run.length) spaceRun(nodes[upper], nodes[parent])
        upper = parent
        run.length = 0
      } else run.push(parent)
      index = parent
    }
  }
}

function orderByParents(nodes: Map<string, TopologyNode>) {
  const remaining = new Map<string, number>()
  const children = new Map<string, string[]>()
  const ordered: TopologyNode[] = []
  for (const node of nodes.values()) {
    let count = 0
    for (const parent of node.parents) {
      if (!nodes.has(parent)) continue
      const list = children.get(parent) ?? []
      list.push(node.oid)
      children.set(parent, list)
      count++
    }
    remaining.set(node.oid, count)
    if (!count) ordered.push(node)
  }
  for (let index = 0; index < ordered.length; index++) {
    for (const child of children.get(ordered[index].oid) ?? []) {
      const count = remaining.get(child)! - 1
      remaining.set(child, count)
      if (!count) ordered.push(nodes.get(child)!)
    }
  }
  return ordered.reverse()
}

function withPullMerges(topology: TopologyNode[], merges: PullMerge[]) {
  const nodes = new Map(topology.map(node => [node.oid, node]))
  const gitParents = new Map<string, string[]>()
  for (const { source, target } of merges) {
    const node = nodes.get(target)
    if (!node?.parents.length || source === target || !nodes.has(source) || node.parents.includes(source)) continue
    if (!gitParents.has(target)) gitParents.set(target, node.parents)
    nodes.set(target, { ...node, parents: [...node.parents, source] })
  }
  if (!gitParents.size) return { topology, gitParents }

  let ordered = orderByParents(nodes)
  if (ordered.length !== nodes.size) {
    // PR metadata can point to a descendant of the merge target. Discard added
    // edges within the blocked portion of the graph, preserving every Git edge.
    const orderedOids = new Set(ordered.map(node => node.oid))
    for (const [oid, parents] of gitParents) {
      if (orderedOids.has(oid)) continue
      const node = nodes.get(oid)!
      const sources = node.parents.slice(parents.length).filter(source => orderedOids.has(source))
      nodes.set(oid, { ...node, parents: [...parents, ...sources] })
      if (!sources.length) gitParents.delete(oid)
    }
    ordered = orderByParents(nodes)
  }
  return { topology: ordered, gitParents }
}

export function layoutWorkspaceGraph(topology: TopologyNode[], remoteTips: string[],
  defaultBranchTips: DefaultBranchTips | null, changes: GraphChanges[], refs: GraphBranch[] = [],
  removed?: Set<string>, pullMerges?: PullMerge[], removedReference?: string, foldOptions?: GraphFoldOptions) {
  const commits = refs.length ? new Set(topology.map(node => node.oid)) : undefined
  const branches = new Map(refs.filter(branch => commits?.has(branch.oid)).map(branch => [branch.reference, branch]))
  const changesNodes = changes.map(({ path, branch, head, mergeHeads }) => {
    const checkout = checkoutNodeKey(branch, head, branches)
    return { path, parents: checkout ? [checkout, ...new Set(mergeHeads.filter(oid => oid !== head))] : [] }
  })
  return layoutGraph(topology, remoteTips, defaultBranchTips, removed, pullMerges,
    { branches: [...branches.values()], changes: changesNodes, removedReference }, foldOptions)
}

export function layoutGraph(topology: TopologyNode[], remoteTips: string[],
  defaultBranchTips: DefaultBranchTips | null = null, removed?: Set<string>, pullMerges?: PullMerge[], virtual?: VirtualNodes,
  foldOptions?: GraphFoldOptions) {
  const combined = pullMerges?.length ? withPullMerges(topology, pullMerges) : undefined
  const branchByKey = new Map(virtual?.branches.map(branch => [branchNodeKey(branch.reference), branch]))
  const tracking = new Map<string, GraphBranch[]>()
  for (const branch of branchByKey.values()) {
    if (branch.remote || !branch.upstream?.startsWith('refs/remotes/origin/')) continue
    const upstream = branchByKey.get(branchNodeKey(branch.upstream))
    if (!upstream?.remote || upstream.oid !== branch.oid) continue
    const group = tracking.get(upstream.reference) ?? [upstream]
    group.push(branch)
    tracking.set(upstream.reference, group)
  }
  const aliasesByKey = new Map<string, GraphBranch[]>()
  const aliasKeys = new Map<string, string>()
  for (const group of tracking.values()) {
    const primary = group.find(branch => branch.reference === defaultBranchTips?.localReference)
      ?? group[1]
    const key = branchNodeKey(primary.reference)
    const aliases = [...group.slice(1).filter(branch => branch !== primary), group[0]]
    aliasesByKey.set(key, aliases)
    for (const alias of aliases) {
      const aliasKey = branchNodeKey(alias.reference)
      aliasKeys.set(aliasKey, key)
      branchByKey.delete(aliasKey)
    }
  }
  const layoutKey = (key: string) => aliasKeys.get(key) ?? key
  const changesByKey = new Map(virtual?.changes.map(change => [changesNodeKey(change.path), change]))
  const input = [...changesByKey].map(([oid, { parents }]) => ({ oid, parents: parents.map(layoutKey) }))
  for (const [key, branch] of branchByKey) input.push({ oid: key, parents: [branch.oid] })
  const records = input.concat(combined?.topology ?? topology)
  // A commit always sorts before its parents. Use the OID to break ties independently of rev-list's roots.
  const generation = new Map<string, number>()
  for (let index = records.length - 1; index >= 0; index--) {
    const { oid, parents } = records[index]
    let height = 0
    for (const parent of parents) height = Math.max(height, generation.get(parent) ?? 0)
    generation.set(oid, height + 1)
  }
  records.sort((a, b) =>
    generation.get(b.oid)! - generation.get(a.oid)! || (a.oid < b.oid ? -1 : Number(a.oid > b.oid)))
  const byOid = new Map(records.map(({ oid }, index) => [oid, index]))
  const removedKey = virtual?.removedReference && branchNodeKey(virtual.removedReference)
  const removesBranchNode = removedKey && !aliasesByKey.has(layoutKey(removedKey))
  const removing = removed?.size || removesBranchNode
    ? records.map(({ oid }) => (removesBranchNode && oid === removedKey) || !!removed?.has(oid)) : undefined
  const parents = records.map(record => record.parents
    .map(oid => byOid.get(oid) ?? -1))
  const published = new Uint8Array(records.length)
  for (const oid of remoteTips) {
    const index = byOid.get(oid)
    if (index !== undefined) published[index] = 1
  }
  for (let index = 0; index < records.length; index++) {
    if (!published[index]) continue
    for (const parent of parents[index]) {
      if (parent !== -1) published[parent] = 1
    }
  }

  const trackOf = new Int32Array(records.length).fill(-1)
  const tracks: Track[] = []
  function follow(start: number) {
    if (trackOf[start] !== -1) return
    const color = tracks.length
    let bottom = start
    for (let index = start; index !== -1 && trackOf[index] === -1; index = parents[index][0] ?? -1) {
      trackOf[index] = color
      bottom = index
    }
    tracks.push({ color, lane: 0, start: 0, end: 0, top: start, bottom })
  }
  const localDefault = defaultBranchTips?.local == null ? undefined : byOid.get(defaultBranchTips.local)
  const remoteDefault = defaultBranchTips?.remote == null ? undefined : byOid.get(defaultBranchTips.remote)
  const remoteReference = defaultBranchTips?.remoteReference
  const remoteNode = remoteReference && remoteDefault !== undefined
    ? byOid.get(layoutKey(branchNodeKey(remoteReference))) : undefined
  // Seed the first track with the named remote ref, including its arrow and first-parent history.
  let defaultIndex = remoteNode ?? remoteDefault ?? localDefault
  if (remoteNode === undefined && localDefault !== undefined && remoteDefault !== undefined) {
    // Without ref nodes, both default commits can share the left track if the local default is ahead.
    for (let index = localDefault; index !== -1 && index <= remoteDefault; index = parents[index][0] ?? -1) {
      if (index !== remoteDefault) continue
      defaultIndex = localDefault
      break
    }
  }
  if (defaultIndex !== undefined) follow(defaultIndex)

  const changesIndexes = new Set([...changesByKey.keys()].map(key => byOid.get(key)!))
  const branchIndexes = records.flatMap(({ oid }, index) => branchByKey.has(oid) ? [index] : [])
  function branchPriority(index: number) {
    const branch = branchByKey.get(records[index].oid)!
    if (branch.reference === defaultBranchTips?.localReference) return 0
    return branch.remote ? 2 : 1
  }
  // A newly named ref must not take the continuation away from the default branch.
  const continuationBranch = new Map<number, number>()
  for (const index of branchIndexes) {
    const parent = parents[index][0]
    const preferred = continuationBranch.get(parent)
    if (preferred === undefined || branchPriority(index) < branchPriority(preferred)) {
      continuationBranch.set(parent, index)
    }
  }
  const synthetic = new Set([...branchIndexes, ...changesIndexes])
  for (let index = 0; index < records.length; index++) {
    if (!synthetic.has(index)) follow(index)
  }
  // Virtual children can extend a free track without taking it from a commit.
  for (const index of synthetic) {
    const parent = parents[index][0]
    const track = tracks[trackOf[parent]]
    if (track && track.top === parent && (changesIndexes.has(index) || continuationBranch.get(parent) === index)) {
      trackOf[index] = track.color
      track.top = index
    } else follow(index)
  }
  const namedTracks = new Set<number>()
  for (const index of branchIndexes) {
    if (trackOf[index] === trackOf[parents[index][0]]) namedTracks.add(trackOf[index])
  }
  const { depth, maxDepth } = placeRows(parents, trackOf, changesIndexes, namedTracks, continuationBranch)
  // Reserve the source column up to the highest merge that reads from it.
  // Split the first-parent chain only if another commit would land on that line.
  const firstMergeRow = new Uint32Array(records.length).fill(maxDepth + 1)
  for (let child = 0; child < records.length; child++) {
    for (let order = 1; order < parents[child].length; order++) {
      const source = parents[child][order]
      if (source >= 0) firstMergeRow[source] = Math.min(firstMergeRow[source], depth[child])
    }
  }
  for (const original of tracks.slice()) {
    const segments: { top: number; bottom: number }[] = []
    let top = original.top
    for (let child = top; child !== original.bottom; child = parents[child][0]) {
      const source = parents[child][0]
      if (depth[child] < firstMergeRow[source]) continue
      segments.push({ top, bottom: child })
      top = source
    }
    if (!segments.length) continue
    segments.push({ top, bottom: original.bottom })
    // Keep the merged side's original color and column priority. Only its
    // continuation needs a new track. The default tip always owns column zero.
    const keep = original.color === 0 ? segments[0] : segments[segments.length - 1]
    Object.assign(original, keep)
    for (const segment of segments) {
      if (segment === keep) continue
      const color = tracks.length
      tracks.push({ ...segment, color, lane: 0, start: 0, end: 0 })
      for (let index = segment.top; ; index = parents[index][0]) {
        trackOf[index] = color
        if (index === segment.bottom) break
      }
    }
  }
  for (const track of tracks) {
    track.start = depth[track.top]
    track.end = depth[track.bottom]
  }

  const forks = new Map<number, Route[]>()
  const merges = new Map<number, Route[]>()
  for (let child = 0; child < records.length; child++) {
    parents[child].forEach((parent, order) => {
      if (parent === -1 || (order === 0 && trackOf[child] === trackOf[parent])) return
      const secondary = order > 0
      const target = secondary ? merges : forks
      const row = secondary ? depth[child] : depth[parent]
      const routes = target.get(row) ?? []
      routes.push({ child, parent })
      target.set(row, routes)
      // Include the leg of the connector when deciding whether tracks can share a column.
      if (secondary) {
        const track = tracks[trackOf[parent]]
        track.start = Math.min(track.start, depth[child])
      } else {
        const track = tracks[trackOf[child]]
        track.end = Math.max(track.end, depth[parent] - .5)
        const base = tracks[trackOf[parent]]
        base.start = Math.min(base.start, depth[parent] - .5)
      }
    })
  }
  const initialLaneCount = layoutLanes(tracks)
  const originTracks = new Set<number>()
  for (const branch of virtual?.branches ?? []) {
    if (branch.remote && branch.reference.startsWith('refs/remotes/origin/')) {
      originTracks.add(trackOf[byOid.get(layoutKey(branchNodeKey(branch.reference)))!])
      originTracks.add(trackOf[byOid.get(branch.oid)!])
    }
  }
  // Changes makes a branch active. An idle ref above a merge source is a
  // preview of the continuation even when it shares the source's track.
  const changesParents = new Set([...changesIndexes].map(index => parents[index][0]))
  const dimmedBranches = new Set(branchIndexes.filter(index => {
    const parent = parents[index][0]
    return !changesParents.has(index) && (trackOf[index] !== trackOf[parent]
      || (trackOf[index] !== 0 && firstMergeRow[parent] <= maxDepth))
  }))
  const fullOpacityHeads = tracks.map(({ top, color }) => {
    const parent = parents[top][0]
    return dimmedBranches.has(top) && trackOf[parent] === color ? parent : top
  })
  const routing = trackConnections(tracks, depth, trackOf, forks, merges, dimmedBranches, fullOpacityHeads)
  reduceLaneCrossings(tracks, initialLaneCount, originTracks, routing, 'columns')
  let laneCount = initialLaneCount > 2 ? compactLanes(tracks, initialLaneCount) : initialLaneCount

  if (laneCount > 3) {
    const children = new Map<Track, Track[]>()
    for (const routes of forks.values()) {
      for (const { parent, child } of routes) {
        const source = tracks[trackOf[parent]]
        const branches = children.get(source) ?? []
        branches.push(tracks[trackOf[child]])
        children.set(source, branches)
      }
    }
    compactLanes(tracks, laneCount, children)
  }

  reduceLaneCrossings(tracks, laneCount, originTracks, routing, 'overlapping tracks')

  // Relocation can empty a column. Closing those gaps preserves every crossing.
  const usedLanes = [...new Set(tracks.map(track => track.lane))].sort((a, b) => a - b)
  if (usedLanes.length < laneCount) {
    const compact = new Map(usedLanes.map((lane, index) => [lane, index]))
    for (const track of tracks) track.lane = compact.get(track.lane)!
    laneCount = usedLanes.length
  }

  // One horizontal line per parent and side. Disjoint spans can use the same height.
  function groupRoutes(rows: Map<number, Route[]>) {
    const result = new Map<number, { groups: { routes: Route[]; level: number }[]; levels: number }>()
    for (const [row, routes] of rows) {
      const bySource = new Map<number, { routes: Route[]; left: number; right: number; level: number }>()
      for (const route of routes) {
        const source = tracks[trackOf[route.parent]].lane
        const dest = tracks[trackOf[route.child]].lane
        const key = route.parent * 3 + Math.sign(dest - source) + 1
        const group = bySource.get(key) ?? { routes: [], left: source, right: source, level: 0 }
        group.routes.push(route)
        group.left = Math.min(group.left, dest)
        group.right = Math.max(group.right, dest)
        bySource.set(key, group)
      }
      const groups = [...bySource.values()].sort((a, b) => a.left - b.left || a.right - b.right)
      const occupied = new MinHeap<{ right: number; level: number }>(item => item.right)
      let levels = 0
      for (const group of groups) {
        group.level = occupied.peek()?.right < group.left ? occupied.pop().level : levels++
        occupied.push(group)
      }
      result.set(row, { groups, levels })
    }
    return result
  }
  // Give each merge a clear horizontal run, moving unrelated nodes out of its path.
  const mergeBands = new Map<number, { index: number; left: number; right: number }[]>()
  for (const row of merges.keys()) mergeBands.set(row, [])
  for (let index = 0; index < records.length; index++) {
    const band = mergeBands.get(depth[index])
    if (!band) continue
    const lane = tracks[trackOf[index]].lane
    let left = lane
    let right = lane
    for (const parent of parents[index].slice(1)) {
      if (parent < 0) continue
      const other = tracks[trackOf[parent]].lane
      left = Math.min(left, other)
      right = Math.max(right, other)
    }
    band.push({ index, left, right })
  }
  const offsets = new Uint32Array(records.length)
  const bandLevels = new Map<number, number>()
  for (const [row, band] of mergeBands) {
    const occupied = new MinHeap<{ right: number; level: number }>(item => item.right)
    let levels = 0
    for (const item of band.sort((a, b) => a.left - b.left || a.right - b.right)) {
      const level = occupied.peek()?.right < item.left ? occupied.pop().level : levels++
      occupied.push({ right: item.right, level })
      offsets[item.index] = level * lineSpacing
    }
    bandLevels.set(row, levels)
  }
  // A fork shares its source's merge height when that line is clear of the
  // nodes and other horizontals on the merge row. A child below that row moves
  // up only within its own reserved lane, so this never changes the columns.
  // Otherwise the fork keeps its own channel above the source.
  const alignedForks: { routes: Route[]; row: number; offset: number }[] = []
  const stackedForks = new Map(forks)
  const mergeAlignedForks = forkMergeRows(parents, trackOf, depth)
  if (mergeAlignedForks.size) {
    const laneTracks = new Map<number, Track[]>()
    for (const child of mergeAlignedForks.keys()) laneTracks.set(tracks[trackOf[child]].lane, [])
    for (const track of tracks) laneTracks.get(track.lane)?.push(track)
    for (const list of laneTracks.values()) list.sort((a, b) => a.start - b.start)
    // Tracks in one lane never overlap, so only the nearest one above can block.
    const canRise = (child: number, row: number) => {
      const track = tracks[trackOf[child]]
      if (track.start <= row) return true
      const lane = track.lane
      const list = laneTracks.get(lane)!
      const above = list[atOrBelow(list, track.start, other => other.start) - 1]
      return !(above && above.end >= row)
        && !mergeBands.get(row)?.some(item => item.left < lane && item.right > lane)
    }
    const candidates = new Map<number, Route[]>()
    for (const [child, row] of mergeAlignedForks) {
      if (depth[child] >= row && !canRise(child, row - 1)) continue
      const parent = parents[child][0]
      const side = Math.sign(tracks[trackOf[child]].lane - tracks[trackOf[parent]].lane)
      const key = parent * 3 + side + 1
      const routes = candidates.get(key) ?? []
      routes.push({ child, parent })
      candidates.set(key, routes)
    }
    const claimed: { row: number; offset: number; left: number; right: number }[] = []
    for (const routes of candidates.values()) {
      const { parent } = routes[0]
      const row = mergeAlignedForks.get(routes[0].child)!
      const merge = merges.get(row)?.find(route => route.parent === parent)
      if (!merge) continue
      const offset = offsets[merge.child]
      let left = tracks[trackOf[parent]].lane
      let right = left
      for (const { child } of routes) {
        left = Math.min(left, tracks[trackOf[child]].lane)
        right = Math.max(right, tracks[trackOf[child]].lane)
      }
      // Every node on a merge row has a band entry spanning its own connectors.
      const crosses = (a: number, b: number) => a < right && b > left
      const band = mergeBands.get(row)!
      const blocked = band.some(item => offsets[item.index] === offset && crosses(item.left, item.right)
        && !routes.some(route => route.child === item.index))
        || claimed.some(other => other.row === row && other.offset === offset && crosses(other.left, other.right))
      if (blocked) continue
      claimed.push({ row, offset, left, right })
      alignedForks.push({ routes, row, offset })
      for (const { child } of routes) {
        if (depth[child] < row) continue
        const index = band.findIndex(item => item.index === child)
        if (index >= 0) band.splice(index, 1)
        depth[child] = row - 1
        offsets[child] = 0
        const track = tracks[trackOf[child]]
        track.start = Math.min(track.start, row - 1)
        const lane = track.lane
        mergeBands.get(row - 1)?.push({ index: child, left: lane, right: lane })
      }
      const sourceRow = depth[parent]
      const remaining = stackedForks.get(sourceRow)!.filter(route => !routes.some(other => other.child === route.child))
      if (remaining.length) stackedForks.set(sourceRow, remaining)
      else stackedForks.delete(sourceRow)
    }
  }
  const forkRows = groupRoutes(stackedForks)
  const y = new Float64Array(maxDepth + 1)
  const extraLabelSpace = new Map<number, number>()
  for (const [key, aliases] of aliasesByKey) {
    const row = depth[byOid.get(key)!]
    extraLabelSpace.set(row, Math.max(extraLabelSpace.get(row) ?? 0, aliases.length * branchLabelPitch))
  }
  let previousBottom = graphOrigin.y - rowPitch
  for (let row = 0; row < y.length; row++) {
    const forksHere = forkRows.get(row)?.levels ?? 0
    const band = mergeBands.get(row)
    const forkGap = band ? lineSpacing : forkOffset
    y[row] = previousBottom + (forksHere ? Math.max(rowPitch, forkGap + forksHere * lineSpacing) : rowPitch)
    const levels = bandLevels.get(row) ?? 0
    previousBottom = y[row] + Math.max(0, levels - 1) * lineSpacing + (extraLabelSpace.get(row) ?? 0)
  }

  const nodes: GraphNode[] = records.map(({ oid, parents }, index) => {
    const { lane, color } = tracks[trackOf[index]]
    const branch = branchByKey.get(oid)
    const branchAliases = aliasesByKey.get(oid)
    const position = { x: laneX(lane), y: y[depth[index]] + offsets[index], color,
      remote: branch ? branch.remote || !!branchAliases?.some(alias => alias.remote) : !!published[index],
      parents: combined?.gitParents.get(oid)?.length ?? parents.length }
    const change = changesByKey.get(oid)
    return branch ? { ...position, oid: null, branch, branchAliases, dimmed: dimmedBranches.has(index) }
      : change ? { ...position, oid: null, changesPath: change.path } : { ...position, oid }
  })

  const connectors: GraphStroke[] = []
  const vertical: GraphStroke[][] = Array.from({ length: laneCount }, () => [])
  // Use ancestry rather than row, lane or display color to identify moving edges.
  // A shared rail may be split into several spans of the same style.
  const segmentCounts = new Map<string, number>()
  function segmentId(owner: string, dashed: boolean, dimmed: boolean, removed: boolean) {
    const key = owner + ':' + Number(dashed) + Number(dimmed) + Number(removed)
    const index = segmentCounts.get(key) ?? 0
    segmentCounts.set(key, index + 1)
    return key + ':' + index
  }
  function upright(id: string, lane: number, x: number, a: number, b: number, color: number, solidTop: number, fullOpacityTop = -Infinity,
    removal: boolean | [number, number][] = false) {
    const top = Math.min(a, b)
    const bottom = Math.max(a, b)
    const transitions = [solidTop, fullOpacityTop].sort((a, b) => a - b)
    let start = top
    for (const boundary of [...transitions, bottom]) {
      const end = Math.min(boundary, bottom)
      if (start >= end) continue
      const dimmed = end <= fullOpacityTop
      const dashed = end <= solidTop
      function segment(from: number, to: number, disappearing: boolean) {
        if (from < to) vertical[lane].push({ id: segmentId(id, dashed, dimmed, disappearing), x1: x, y1: from, x2: x, y2: to, color, dimmed,
          ...(dashed ? { dashed } : {}), ...(disappearing ? { removing: true } : {}) })
      }
      if (typeof removal === 'boolean') segment(start, end, removal)
      else {
        let from = start
        for (let index = atOrBelow(removal, start, span => span[1]); index < removal.length; index++) {
          const [first, last] = removal[index]
          if (first >= end) break
          const split = Math.max(from, first)
          const stop = Math.min(last, end)
          segment(from, split, false)
          segment(split, stop, true)
          from = stop
        }
        segment(from, end, false)
      }
      start = end
    }
  }
  function sideways(id: string, x1: number, x2: number, y: number, color: number, dashed: boolean, dimmed: boolean, disappearing: boolean) {
    if (x1 !== x2) connectors.push({ id: segmentId(id, dashed, dimmed, disappearing), x1, y1: y, x2, y2: y, color, dashed, dimmed, ...(disappearing ? { removing: true } : {}) })
  }

  const railTop = tracks.map(track => nodes[track.top].y)
  const keptRailSpans = new Map<number, [number, number][]>()
  function keepRail(color: number, top: number, bottom: number, disappearing: boolean) {
    if (!removing || disappearing || top >= bottom) return
    const spans = keptRailSpans.get(color) ?? []
    spans.push([top, bottom])
    keptRailSpans.set(color, spans)
  }
  // Shared segments stay solid wherever a committed edge still uses them.
  const solidRailTop = tracks.map(track => {
    if (!changesIndexes.has(track.top)) return nodes[track.top].y
    const parent = parents[track.top][0]
    return trackOf[parent] === track.color ? nodes[parent].y : Infinity
  })
  const fullOpacityRailTop = fullOpacityHeads.map(index => nodes[index].y)
  function extendRail({ color, y: parentY }: GraphNode, y: number, dashed: boolean, dimmed: boolean, disappearing: boolean) {
    railTop[color] = Math.min(railTop[color], y)
    keepRail(color, y, parentY, disappearing)
    if (!dashed) solidRailTop[color] = Math.min(solidRailTop[color], y)
    if (!dimmed) fullOpacityRailTop[color] = Math.min(fullOpacityRailTop[color], y)
  }
  const arrivals = new Map<number, Route[]>()
  for (const routes of merges.values()) {
    for (const route of routes) {
      const base = nodes[route.parent]
      const node = nodes[route.child]
      const key = route.child * 2 + Number(base.x <= node.x)
      const side = arrivals.get(key) ?? []
      side.push(route)
      arrivals.set(key, side)
      extendRail(base, node.y + radius, changesIndexes.has(route.child), false, !!removing?.[route.child])
    }
  }
  function curve(id: string, from: Point, a: Point, b: Point, to: Point, color: number, fromColor?: number, dimmed?: boolean, dashed?: boolean, disappearing?: boolean) {
    connectors.push({ id, x1: from.x, y1: from.y, x2: to.x, y2: to.y, controls: [a, b], color, fromColor, dimmed, dashed,
      ...(disappearing ? { removing: true } : {}) })
  }
  const routeDashed = (route: Route) => changesIndexes.has(route.child)
  const routeDimmed = routing.forkDimmed
  const forkChannels = alignedForks.map(({ routes, row, offset }) => ({ routes, channel: y[row] + offset }))
  for (const [row, { groups }] of forkRows) {
    const gap = mergeBands.has(row) ? lineSpacing : forkOffset
    for (const { routes, level } of groups) forkChannels.push({ routes, channel: y[row] - gap - level * lineSpacing })
  }
  for (const { routes, channel } of forkChannels) {
    const base = nodes[routes[0].parent]
    const direction = Math.sign(nodes[routes[0].child].x - base.x)
    const fork = 'fork:' + graphNodeKey(base) + ':' + direction
    const splitY = channel + radius
    const dashed = routes.every(routeDashed)
    const dimmed = routes.every(routeDimmed)
    const disappearing = !!removing && routes.every(route => removing[route.child])
    extendRail(base, splitY, dashed, dimmed, disappearing)
    const run = base.x + direction * radius
    curve(fork + ':' + Number(dimmed), { x: base.x, y: splitY }, { x: base.x, y: splitY - tangent },
      { x: run - direction * tangent, y: channel }, { x: run, y: channel }, base.color, undefined, dimmed, dashed, disappearing)
    let farthest = run
    let solidEnd = run
    let fullOpacityEnd = run
    let keptEnd = run
    for (const route of routes) {
      const node = nodes[route.child]
      const lane = tracks[trackOf[route.child]].lane
      const { x, color, y: top } = node
      const dashed = routeDashed(route)
      const dimmed = routeDimmed(route)
      const solidTop = dashed ? Infinity : -Infinity
      const fullOpacityTop = dimmed ? Infinity : -Infinity
      const start = x - direction * radius
      if ((start - farthest) * direction > 0) farthest = start
      if (!dashed && (start - solidEnd) * direction > 0) solidEnd = start
      if (!dimmed && (start - fullOpacityEnd) * direction > 0) fullOpacityEnd = start
      const removingRoute = !!removing?.[route.child]
      if (!removingRoute && (start - keptEnd) * direction > 0) keptEnd = start
      const end = channel - radius
      const leg = 'leg:' + graphNodeKey(base) + ':' + graphNodeKey(node)
      curve(leg + ':' + Number(dimmed), { x: start, y: channel }, { x: start + direction * tangent, y: channel },
        { x, y: end + tangent }, { x, y: end }, color, base.color, dimmed, dashed, removingRoute)
      upright(leg, lane, x, top, end, color, solidTop, fullOpacityTop, removingRoute)
    }
    let start = run
    for (const end of [solidEnd, fullOpacityEnd, farthest, ...(removing ? [keptEnd] : [])].sort((a, b) => direction * (a - b))) {
      sideways(fork, start, end, channel, base.color,
        direction * (end - solidEnd) > 0, direction * (end - fullOpacityEnd) > 0, direction * (end - keptEnd) > 0)
      start = end
    }
  }

  for (const [key, routes] of arrivals) {
    const node = nodes[routes[0].child]
    const disappearing = !!removing?.[routes[0].child]
    const dashed = routeDashed(routes[0])
    const squashArrival = node.parents === 1 && node.oid !== null && combined?.gitParents.has(node.oid)
    const direction = key % 2 ? 1 : -1
    if (direction > 0) node.incomingLeft = true
    else node.incomingRight = true
    // Parents on one side join a single straight segment on the target's centerline.
    const entries = routes.map(route => {
      const base = nodes[route.parent]
      const splitY = node.y + radius
      const dimmed = routing.mergeDimmed(route)
      const x = base.x + direction * radius
      const id = 'merge:' + graphNodeKey(base) + ':' + graphNodeKey(node)
      curve(id, { x: base.x, y: splitY }, { x: base.x, y: splitY - tangent },
        { x: x - direction * tangent, y: node.y }, { x, y: node.y }, base.color, undefined, dimmed, dashed, disappearing)
      return { id, x, color: base.color, dimmed }
    }).sort((a, b) => direction * (a.x - b.x))
    const tip = node.x - direction * 10
    let dimmed = true
    for (const [index, entry] of entries.entries()) {
      dimmed &&= entry.dimmed
      const next = entries[index + 1]
      const end = next?.x ?? tip
      if (entry.x !== end) connectors.push({ id: entry.id + ':shaft', x1: entry.x, x2: end, y1: node.y, y2: node.y,
        color: index ? node.color : entry.color, dimmed, arrow: !next, dashed,
        ...(!next && squashArrival ? { doubleArrow: true } : {}),
        ...(disappearing ? { removing: true } : {}) })
    }
  }
  const connectorIndex = strokeIndex(connectors.sort((a, b) => topOf(a) - topOf(b)))
  const protectedRows = new Set([...forkRows.keys(), ...mergeBands.keys()])
  spaceLinearCommits(nodes, y, depth, parents, tracks, synthetic, forks, merges, connectorIndex, protectedRows)
  const byLane: GraphNode[][] = Array.from({ length: laneCount }, () => [])
  for (const [index, node] of nodes.entries()) byLane[tracks[trackOf[index]].lane].push(node)
  for (const lane of byLane) lane.sort((a, b) => a.y - b.y)

  for (const track of tracks) {
    const x = laneX(track.lane)
    const bottom = nodes[track.bottom].y
    const solidTop = solidRailTop[track.color]
    const top = railTop[track.color]
    const disappearing: [number, number][] = []
    if (removing) {
      for (let child = track.top; child !== track.bottom; child = parents[child][0]) {
        keepRail(track.color, nodes[child].y, nodes[parents[child][0]].y, removing[child])
      }
      let start = top
      for (const [first, last] of (keptRailSpans.get(track.color) ?? []).sort((a, b) => a[0] - b[0])) {
        if (first > start) disappearing.push([start, first])
        start = Math.max(start, last)
      }
      if (start < bottom) disappearing.push([start, bottom])
    }
    const railId = 'rail:' + graphNodeKey(nodes[track.bottom])
    upright(railId, track.lane, x, top, bottom, track.color, solidTop,
      fullOpacityRailTop[track.color], disappearing.length ? disappearing : false)
  }
  // Keep track IDs for routing, but separate the displayed hues at each fork.
  const displayColors = new Float64Array(tracks.length)
  for (let index = records.length - 1; index >= 0; index--) {
    const color = trackOf[index]
    if (tracks[color].bottom !== index) continue
    const parent = parents[index][0]
    displayColors[color] = color
    if (parent === undefined || parent < 0) continue
    const parentHue = branchHue(displayColors[trackOf[parent]])
    const difference = (branchHue(color) - parentHue + 540) % 360 - 180
    if (Math.abs(difference) < 45) {
      displayColors[color] += (difference < 0 ? -60 : 60) / hueStep
    }
  }
  for (const node of nodes) node.color = displayColors[node.color]
  for (const strokes of [connectors, ...vertical]) {
    for (const stroke of strokes) {
      stroke.color = displayColors[stroke.color]
      if (stroke.fromColor !== undefined) {
        stroke.fromColor = displayColors[stroke.fromColor]
      }
    }
  }
  const indexes = vertical.map(strokes => strokeIndex(strokes.sort((a, b) => a.y1 - b.y1)))
  const size = { x: laneX(Math.max(0, laneCount - 1)) + lanePitch, y: previousBottom + rowPitch }
  // Keep the full routing and its indexes. A fold only removes empty row space
  // outside the bands reserved for merge arrows and fork curves.
  const folds = foldOptions && createGraphFolds(nodes, parents, trackOf, depth, y,
    protectedRows, foldOptions)

  // Fold cuts change the distances between visible rows, including on other lanes.
  // Keep the uncompressed coordinates for fold membership and restore them on expansion.
  const unfoldedY = folds?.hasFolds() ? Float64Array.from(nodes, node => node.y) : undefined
  const railEnds = unfoldedY && vertical.map(strokes => new Set(strokes.flatMap(stroke => [stroke.y1, stroke.y2])))
  function spaceFoldedView() {
    if (!folds || !unfoldedY || !railEnds) return
    for (let i = 0; i < nodes.length; i++) nodes[i].y = unfoldedY[i]
    if (!folds.hasCuts()) return

    const anchored = new Set<number>()
    for (const [index, node] of nodes.entries()) {
      if (folds.forNode(node) || railEnds[tracks[trackOf[index]].lane].has(node.y)) anchored.add(index)
    }
    const grid = y.filter((_, row) => !folds.isCutRow(row)).map(folds.project)
    for (const node of nodes) node.y = folds.project(node.y)
    const edges = connectors.flatMap(stroke => projectStroke(stroke, folds.project)).sort((a, b) => topOf(a) - topOf(b))
    spaceLinearCommits(nodes, grid, undefined, parents, tracks, synthetic, forks, merges,
      strokeIndex(edges), undefined, anchored)
    for (const [index, node] of nodes.entries()) {
      const original = unfoldedY[index]
      node.y = node.y === folds.project(original) ? original : folds.unproject(node.y)
    }
  }
  spaceFoldedView()

  function openFold(id: string) {
    if (!folds?.open(id)) return false
    spaceFoldedView()
    return true
  }

  function view(bounds: GraphBounds): GraphView {
    if (folds) bounds = { ...bounds, top: folds.unproject(bounds.top), bottom: folds.unproject(bounds.bottom, true) }
    const visibleNodes: GraphNode[] = []
    const strokes: GraphStroke[] = []
    const firstLane = Math.max(0, Math.floor((bounds.left - graphOrigin.x) / lanePitch))
    const lastLane = Math.min(laneCount - 1, Math.ceil((bounds.right - graphOrigin.x) / lanePitch))
    for (let lane = firstLane; lane <= lastLane; lane++) {
      const items = byLane[lane]
      for (let index = atOrBelow(items, bounds.top, node => node.y); index < items.length && items[index].y <= bounds.bottom; index++) {
        const node = items[index]
        if (node.x > bounds.right + 25 || node.x + lanePitch < bounds.left) continue
        if (!folds) {
          visibleNodes.push(node)
          continue
        }
        const fold = folds.forNode(node)
        if (fold?.range && !fold.open) {
          if (node === fold.range.first) visibleNodes.push({
            ...node, y: folds.project(node.y), oid: null, fold: { id: fold.id, count: fold.range.count },
          })
          // The hidden commits follow each other on one track. Skip the whole
          // span even when the viewport intersects a cut thousands of rows long.
          index = atOrBelow(items, fold.range.last.y, item => item.y)
        } else {
          const y = folds.project(node.y)
          visibleNodes.push(fold ? { ...node, y, foldedIn: fold.id } : y === node.y ? node : { ...node, y })
        }
      }
      visibleStrokes(indexes[lane], bounds, strokes)
    }
    visibleStrokes(connectorIndex, bounds, strokes)
    visibleNodes.sort((a, b) => a.y - b.y || a.x - b.x)
    return { nodes: visibleNodes, strokes: folds ? strokes.flatMap(stroke => projectStroke(stroke, folds.project)) : strokes }
  }

  function rawNode(key: string) { return key ? nodes[byOid.get(layoutKey(key)) ?? -1] : undefined }
  function locate(key: string) {
    const node = rawNode(key)
    return node && folds ? { ...node, y: folds.project(node.y) } : node
  }

  function reveal(key: string) {
    const node = rawNode(key)
    const fold = node && folds?.forNode(node)
    const expanded = fold ? openFold(fold.id) : false
    return { point: locate(key), expanded }
  }

  function closeFolds(ids: string[], anchorY: number) {
    if (!folds) return 0
    const anchor = folds.unproject(anchorY)
    if (folds.close(ids)) spaceFoldedView()
    return folds.project(anchor) - anchorY
  }

  const projectY = (y: number) => folds?.project(y) ?? y
  const unprojectY = (y: number) => folds?.unproject(y) ?? y

  function deletionBounds(key: string): (GraphBounds & { tip: Point }) | undefined {
    const tip = locate(key)
    if (!tip) return
    const bounds = { left: tip.x, right: tip.x, top: tip.y, bottom: tip.y, tip: { x: tip.x, y: tip.y } }
    function include(left: number, right: number, top: number, bottom: number) {
      bounds.left = Math.min(bounds.left, left)
      bounds.right = Math.max(bounds.right, right)
      bounds.top = Math.min(bounds.top, projectY(top))
      bounds.bottom = Math.max(bounds.bottom, projectY(bottom))
    }
    if (removing) {
      nodes.forEach((node, index) => { if (removing[index]) include(node.x, node.x, node.y, node.y) })
      for (const strokes of [connectors, ...vertical]) {
        for (const stroke of strokes) {
          if (stroke.removing) include(Math.min(stroke.x1, stroke.x2), Math.max(stroke.x1, stroke.x2), topOf(stroke), bottomOf(stroke))
        }
      }
    }
    return bounds
  }

  return {
    get size() { return folds ? { ...size, y: folds.project(size.y) } : size },
    view, locate, reveal, deletionBounds, closeFolds, projectY, unprojectY,
    openFold,
    expandedFolds: () => folds?.expanded() ?? [],
  }
}
