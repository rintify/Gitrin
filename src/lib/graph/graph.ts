import { graphOrigin, lanePitch, rowPitch, type Point } from './graphViewport.ts'
import type { PullGraphData, PullMerge } from '../github/pullRequests.ts'
import type { Branch, DefaultBranchTips } from '../api.ts'

export interface TopologyNode { oid: string; parents: string[] }
export type GraphBranch = Pick<Branch, 'reference' | 'oid' | 'name' | 'remote'>
export type GraphNode = {
  x: number; y: number; color: number; remote: boolean; remoteOnly: boolean; parents: number
  githubOnly?: boolean; incomingLeft?: boolean; incomingRight?: boolean
} & ({ oid: string | null; branch?: undefined } | { oid: null; branch: GraphBranch })

export const branchNodeKey = (reference: string) => 'branch:' + reference
export const graphNodeKey = ({ oid, branch }: GraphNode) => branch ? branchNodeKey(branch.reference) : oid ?? ''

export function checkoutNodeKey(branch: string | null, head: string | null, refs: ReadonlyMap<string, GraphBranch>) {
  return branch && head && refs.get(branch)?.oid === head ? branchNodeKey(branch) : head
}

interface WorkspaceRefs {
  branches: GraphBranch[]
  headReference: string | null
  removedReference?: string
}

interface VirtualNodes {
  branches: GraphBranch[]
  changes?: string[]
  removedReference?: string
}
export interface GraphStroke {
  id: string
  /** Fraction of the merge drawing phase occupied by this connector. */
  reveal?: [number, number]
  x1: number; y1: number; x2: number; y2: number
  color: number; dimmed?: boolean; fromColor?: number; arrow?: boolean; doubleArrow?: boolean; dashed?: boolean; controls?: [Point, Point]
  removing?: boolean
}
export interface GraphBounds { left: number; top: number; right: number; bottom: number }
export interface GraphView { nodes: GraphNode[]; strokes: GraphStroke[] }

export type GraphRequest =
  | { kind: 'layout'; data: ArrayBuffer; branches: GraphBranch[]; worktreeHeads: string[]; head: string | null; headReference: string | null; defaultBranchTips: DefaultBranchTips | null; changesParents?: string[] }
  | { kind: 'pulls'; data: PullGraphData }
  | { kind: 'view'; id: number; bounds: GraphBounds }
  | { kind: 'locate'; id: number; key: string }
  | { kind: 'deletion'; id: number; reference: string; removed: string[] }
  | { kind: 'clear_deletion' }

export type GraphResponse =
  | { kind: 'ready'; size: Point; empty: boolean }
  | { kind: 'view'; id: number; view: GraphView }
  | { kind: 'locate'; id: number; point?: Point }
  | { kind: 'deletion'; id: number; bounds?: GraphBounds & { tip: Point } }

interface LaneSpan { color: number; lane: number; start: number; end: number }
interface Track extends LaneSpan { top: number; bottom: number }
interface Route { child: number; parent: number }
interface StrokeRange { stroke: GraphStroke; max: number; left?: StrokeRange; right?: StrokeRange }

export function parseTopology(text: string): TopologyNode[] {
  const lines = text.split('\n')
  if (lines.at(-1) === '') lines.pop()
  return lines.map(line => {
    const [oid, ...parents] = line.split(' ')
    return { oid, parents }
  })
}

const remoteOnlyColor = -1
const edgeColor = (color: number, remoteOnly: boolean) => remoteOnly ? remoteOnlyColor : color

const hueStep = 137.508
const branchHue = (color: number) => (211 + color * hueStep) % 360

export function graphColor(color: number, remoteOnly = false) {
  if (remoteOnly || color === remoteOnlyColor) return '#969696'
  return 'hsl(' + branchHue(color) + ' 76% 65%)'
}

class MinHeap<T> {
  private readonly values: T[] = []
  private readonly priority: (item: T) => number

  constructor(priority: (item: T) => number) {
    this.priority = priority
  }

  peek() { return this.values[0] }

  push(item: T) {
    const values = this.values
    let index = values.length
    values.push(item)
    while (index > 0) {
      const parent = (index - 1) >>> 1
      if (this.priority(values[parent]) <= this.priority(item)) break
      values[index] = values[parent]
      index = parent
    }
    values[index] = item
  }

  pop() {
    const values = this.values
    const first = values[0]
    const last = values.pop()
    if (last === undefined || !values.length) return first
    let index = 0
    while (index * 2 + 1 < values.length) {
      let next = index * 2 + 1
      if (next + 1 < values.length && this.priority(values[next + 1]) < this.priority(values[next])) next++
      if (this.priority(values[next]) >= this.priority(last)) break
      values[index] = values[next]
      index = next
    }
    values[index] = last
    return first
  }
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

function atOrBelow<T>(items: T[], target: number, y: (item: T) => number) {
  let first = 0
  let end = items.length
  while (first < end) {
    const mid = (first + end) >>> 1
    if (y(items[mid]) < target) first = mid + 1
    else end = mid
  }
  return first
}

// Measured in graph coordinates so clearance scales with the nodes during zoom.
const lineSpacing = 60
const forkOffset = 36
const radius = 22
const tangent = radius * 0.552285 // cubic approximation of a quarter circle
const laneX = (lane: number) => graphOrigin.x + lane * lanePitch

function placeRows(parents: number[][], trackOf: Int32Array, synthetic: Set<number>) {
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
      if (order === 0 && !synthetic.has(child) && trackOf[child] === trackOf[parent]) continuation[parent] = child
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
      // New work off a previously merged side branch should visibly fork.
      if (trackOf[next] !== 0 && !integrated[next]) continue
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

export function layoutWorkspaceGraph(topology: TopologyNode[], localTips: string[], remoteTips: string[],
  head: string | null, defaultBranchTips: DefaultBranchTips | null, changesParents?: string[], removed?: Set<string>,
  pullMerges?: PullMerge[], refs?: WorkspaceRefs) {
  const commits = refs?.branches.length ? new Set(topology.map(node => node.oid)) : undefined
  const branches = new Map(refs?.branches.filter(branch => commits?.has(branch.oid)).map(branch => [branch.reference, branch]))
  const headKey = checkoutNodeKey(refs?.headReference ?? null, head, branches)
  const changes = changesParents?.map((oid, index) => index === 0 && oid === head ? headKey ?? oid : oid)
  return layoutGraph(topology, localTips, remoteTips, head, defaultBranchTips, removed, pullMerges,
    { branches: [...branches.values()], changes, removedReference: refs?.removedReference })
}

export function layoutGraph(topology: TopologyNode[], localTips: string[], remoteTips: string[], head: string | null,
  defaultBranchTips: DefaultBranchTips | null = null, removed?: Set<string>, pullMerges?: PullMerge[], virtual?: VirtualNodes) {
  const combined = pullMerges?.length ? withPullMerges(topology, pullMerges) : undefined
  const branchByKey = new Map(virtual?.branches.map(branch => [branchNodeKey(branch.reference), branch]))
  const input = virtual?.changes ? [{ oid: '', parents: virtual.changes }] : []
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
  const removing = removed?.size || removedKey ? records.map(({ oid }) => oid === removedKey || !!removed?.has(oid)) : undefined
  const parents = records.map(record => record.parents
    .map(oid => byOid.get(oid) ?? -1))
  const published = new Uint8Array(records.length)
  const local = new Uint8Array(records.length)
  for (const [roots, reachable] of [[remoteTips, published], [localTips, local]] as const) {
    for (const oid of roots) {
      const index = byOid.get(oid)
      if (index !== undefined) reachable[index] = 1
    }
  }
  const headIndex = head === null ? undefined : byOid.get(head)
  if (headIndex !== undefined && head !== '') local[headIndex] = 1
  for (let index = 0; index < records.length; index++) {
    for (const parent of parents[index]) {
      if (parent === -1) continue
      if (published[index]) published[parent] = 1
      if (local[index]) local[parent] = 1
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
  let defaultIndex = remoteDefault ?? localDefault
  if (localDefault !== undefined && remoteDefault !== undefined) {
    // Keep both default tips on the left when the local branch extends the remote's first-parent chain.
    for (let index = localDefault; index !== -1 && index <= remoteDefault; index = parents[index][0] ?? -1) {
      if (index !== remoteDefault) continue
      defaultIndex = localDefault
      break
    }
  }
  if (defaultIndex !== undefined) follow(defaultIndex)

  const changesIndex = byOid.get('')
  const branchIndexes = records.flatMap(({ oid }, index) => branchByKey.has(oid) ? [index] : [])
  const synthetic = new Set(branchIndexes)
  if (changesIndex !== undefined) synthetic.add(changesIndex)
  for (let index = 0; index < records.length; index++) {
    if (!synthetic.has(index)) follow(index)
  }
  // Virtual children can extend a free track without taking it from a commit.
  for (const index of synthetic) {
    const parent = parents[index][0]
    const track = tracks[trackOf[parent]]
    if (track && track.top === parent) {
      trackOf[index] = track.color
      track.top = index
    } else follow(index)
  }
  const { depth, maxDepth } = placeRows(parents, trackOf, synthetic)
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
        track.end = Math.max(track.end, depth[parent])
      }
    })
  }
  const laneCount = layoutLanes(tracks)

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
  const forkRows = groupRoutes(forks)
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
  const y = new Float64Array(maxDepth + 1)
  let previousBottom = graphOrigin.y - rowPitch
  for (let row = 0; row < y.length; row++) {
    const forksHere = forkRows.get(row)?.levels ?? 0
    const band = mergeBands.get(row)
    const forkGap = band ? lineSpacing : forkOffset
    y[row] = previousBottom + (forksHere ? Math.max(rowPitch, forkGap + forksHere * lineSpacing) : rowPitch)
    const occupied = new MinHeap<{ right: number; level: number }>(item => item.right)
    let levels = 0
    for (const item of band?.sort((a, b) => a.left - b.left || a.right - b.right) ?? []) {
      const level = occupied.peek()?.right < item.left ? occupied.pop().level : levels++
      occupied.push({ right: item.right, level })
      offsets[item.index] = level * lineSpacing
    }
    previousBottom = y[row] + Math.max(0, levels - 1) * lineSpacing
  }

  const byLane: GraphNode[][] = Array.from({ length: laneCount }, () => [])
  const nodes: GraphNode[] = records.map(({ oid, parents }, index) => {
    const { lane, color } = tracks[trackOf[index]]
    const branch = branchByKey.get(oid)
    const position = { x: laneX(lane), y: y[depth[index]] + offsets[index], color,
      remote: branch?.remote ?? !!published[index], remoteOnly: branch?.remote ?? (!!published[index] && !local[index]),
      parents: combined?.gitParents.get(oid)?.length ?? parents.length }
    const node = branch ? { ...position, oid: null, branch } : { ...position, oid: oid || null }
    byLane[lane].push(node)
    return node
  })
  for (const lane of byLane) lane.sort((a, b) => a.y - b.y)

  const connectors: GraphStroke[] = []
  const vertical: GraphStroke[][] = Array.from({ length: laneCount }, () => [])
  // Use ancestry rather than row, lane or display color to identify moving edges.
  // A shared rail may be split into several spans of the same style.
  const segmentCounts = new Map<string, number>()
  function segmentId(owner: string, dashed: boolean, gray: boolean, removed: boolean) {
    const key = owner + ':' + Number(dashed) + Number(gray) + Number(removed)
    const index = segmentCounts.get(key) ?? 0
    segmentCounts.set(key, index + 1)
    return key + ':' + index
  }
  function upright(id: string, lane: number, x: number, a: number, b: number, color: number, solidTop: number, coloredTop = -Infinity,
    removal: boolean | [number, number][] = false) {
    const top = Math.min(a, b)
    const bottom = Math.max(a, b)
    const transitions = [solidTop, coloredTop].sort((a, b) => a - b)
    let start = top
    for (const boundary of [...transitions, bottom]) {
      const end = Math.min(boundary, bottom)
      if (start >= end) continue
      const strokeColor = edgeColor(color, end <= coloredTop)
      const dashed = end <= solidTop
      function segment(from: number, to: number, disappearing: boolean) {
        if (from < to) vertical[lane].push({ id: segmentId(id, dashed, strokeColor === remoteOnlyColor, disappearing), x1: x, y1: from, x2: x, y2: to, color: strokeColor,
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
  function sideways(id: string, x1: number, x2: number, y: number, color: number, dashed?: boolean, disappearing?: boolean) {
    if (x1 !== x2) connectors.push({ id: segmentId(id, !!dashed, color === remoteOnlyColor, !!disappearing), x1, y1: y, x2, y2: y, color, dashed, ...(disappearing ? { removing: true } : {}) })
  }

  const railTop = tracks.map(track => nodes[track.top].y)
  const hasRemoteOnly = nodes.some(node => node.remoteOnly)
  const coloredRailSpans = new Map<number, [number, number][]>()
  const keptRailSpans = new Map<number, [number, number][]>()
  function keepRail(color: number, top: number, bottom: number, disappearing: boolean) {
    if (!removing || disappearing || top >= bottom) return
    const spans = keptRailSpans.get(color) ?? []
    spans.push([top, bottom])
    keptRailSpans.set(color, spans)
  }
  function colorRail(color: number, top: number, bottom: number) {
    if (!hasRemoteOnly || top >= bottom) return
    const spans = coloredRailSpans.get(color) ?? []
    spans.push([top, bottom])
    coloredRailSpans.set(color, spans)
  }
  // Shared segments stay solid wherever a committed edge still uses them.
  const solidRailTop = tracks.map(track => {
    if (track.top !== changesIndex) return nodes[track.top].y
    const parent = parents[track.top][0]
    return trackOf[parent] === track.color ? nodes[parent].y : Infinity
  })
  function extendRail({ color, y: parentY }: GraphNode, y: number, dashed: boolean, remoteOnly: boolean, disappearing: boolean) {
    railTop[color] = Math.min(railTop[color], y)
    keepRail(color, y, parentY, disappearing)
    if (!dashed) solidRailTop[color] = Math.min(solidRailTop[color], y)
    if (!remoteOnly) colorRail(color, y, parentY)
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
      extendRail(base, node.y + radius, route.child === changesIndex, node.remoteOnly, !!removing?.[route.child])
    }
  }
  function curve(id: string, from: Point, a: Point, b: Point, to: Point, color: number, fromColor?: number, dimmed?: boolean, dashed?: boolean, disappearing?: boolean, reveal?: [number, number]) {
    connectors.push({ id, reveal, x1: from.x, y1: from.y, x2: to.x, y2: to.y, controls: [a, b], color, fromColor, dimmed, dashed,
      ...(disappearing ? { removing: true } : {}) })
  }
  const routeDashed = (route: Route) => route.child === changesIndex
  const routeRemoteOnly = (route: Route) => nodes[route.child].remoteOnly
  for (const [row, { groups }] of forkRows) {
    const gap = mergeBands.has(row) ? lineSpacing : forkOffset
    for (const { routes, level } of groups) {
      const base = nodes[routes[0].parent]
      const direction = Math.sign(nodes[routes[0].child].x - base.x)
      const fork = 'fork:' + graphNodeKey(base) + ':' + direction
      const channel = y[row] - gap - level * lineSpacing
      const splitY = channel + radius
      const dashed = routes.every(routeDashed)
      const remoteOnly = routes.every(routeRemoteOnly)
      const disappearing = !!removing && routes.every(route => removing[route.child])
      extendRail(base, splitY, dashed, remoteOnly, disappearing)
      const run = base.x + direction * radius
      curve(fork, { x: base.x, y: splitY }, { x: base.x, y: splitY - tangent },
        { x: run - direction * tangent, y: channel }, { x: run, y: channel }, edgeColor(base.color, remoteOnly), undefined, undefined, dashed, disappearing)
      let farthest = run
      let solidEnd = run
      let coloredEnd = run
      let keptEnd = run
      for (const route of routes) {
        const node = nodes[route.child]
        const lane = tracks[trackOf[route.child]].lane
        const { x, color, y: top } = node
        const dashed = routeDashed(route)
        const remoteOnly = routeRemoteOnly(route)
        const solidTop = dashed ? Infinity : -Infinity
        const coloredTop = remoteOnly ? Infinity : -Infinity
        const start = x - direction * radius
        if ((start - farthest) * direction > 0) farthest = start
        if (!dashed && (start - solidEnd) * direction > 0) solidEnd = start
        if (!remoteOnly && (start - coloredEnd) * direction > 0) coloredEnd = start
        const removingRoute = !!removing?.[route.child]
        if (!removingRoute && (start - keptEnd) * direction > 0) keptEnd = start
        const end = channel - radius
        const leg = 'leg:' + graphNodeKey(base) + ':' + graphNodeKey(node)
        curve(leg, { x: start, y: channel }, { x: start + direction * tangent, y: channel },
          { x, y: end + tangent }, { x, y: end }, edgeColor(color, remoteOnly), edgeColor(base.color, remoteOnly), undefined, dashed, removingRoute)
        upright(leg, lane, x, top, end, color, solidTop, coloredTop, removingRoute)
      }
      let start = run
      for (const end of [solidEnd, coloredEnd, farthest, ...(removing ? [keptEnd] : [])].sort((a, b) => direction * (a - b))) {
        sideways(fork, start, end, channel, edgeColor(base.color, direction * (end - coloredEnd) > 0),
          direction * (end - solidEnd) > 0, direction * (end - keptEnd) > 0)
        start = end
      }
    }
  }

  for (const [key, routes] of arrivals) {
    const node = nodes[routes[0].child]
    const disappearing = !!removing?.[routes[0].child]
    const dashed = routes[0].child === changesIndex
    const squashArrival = node.parents === 1 && node.oid !== null && combined?.gitParents.has(node.oid)
    const direction = key % 2 ? 1 : -1
    if (direction > 0) node.incomingLeft = true
    else node.incomingRight = true
    // Parents on one side join a single straight segment on the target's centerline.
    const entries = routes.map(route => {
      const base = nodes[route.parent]
      const splitY = node.y + radius
      const dimmed = railTop[base.color] < splitY
      const color = edgeColor(base.color, node.remoteOnly)
      const x = base.x + direction * radius
      const id = 'merge:' + graphNodeKey(base) + ':' + graphNodeKey(node)
      curve(id, { x: base.x, y: splitY }, { x: base.x, y: splitY - tangent },
        { x: x - direction * tangent, y: node.y }, { x, y: node.y }, color, undefined, dimmed, dashed, disappearing, [0, .18])
      return { id, x, color: base.color, dimmed }
    }).sort((a, b) => direction * (a.x - b.x))
    const tip = node.x - direction * 10
    const distance = tip - entries[0].x
    const progressAt = (x: number) => .18 + .82 * (x - entries[0].x) / distance
    let dimmed = true
    for (const [index, entry] of entries.entries()) {
      dimmed &&= entry.dimmed
      const next = entries[index + 1]
      const end = next?.x ?? tip
      if (entry.x !== end) connectors.push({ id: entry.id + ':shaft', reveal: [progressAt(entry.x), progressAt(end)], x1: entry.x, x2: end, y1: node.y, y2: node.y,
        color: edgeColor(index ? node.color : entry.color, node.remoteOnly), dimmed, arrow: !next, dashed,
        ...(!next && squashArrival ? { doubleArrow: true } : {}),
        ...(disappearing ? { removing: true } : {}) })
    }
  }
  for (const track of tracks) {
    const x = laneX(track.lane)
    const bottom = nodes[track.bottom].y
    const solidTop = solidRailTop[track.color]
    let top = railTop[track.color]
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
    const rail = (from: number, to: number, color: number) =>
      upright(railId, track.lane, x, from, to, color, solidTop, -Infinity, disappearing.length ? disappearing : false)
    if (hasRemoteOnly) {
      // First-parent edges take their child's color. Merge any overlaps with the
      // colored portions of connectors sharing this rail.
      let coloredStart = nodes[track.top].y
      for (let child = track.top; child !== track.bottom; child = parents[child][0]) {
        if (nodes[child].remoteOnly) {
          colorRail(track.color, coloredStart, nodes[child].y)
          coloredStart = nodes[parents[child][0]].y
        }
      }
      colorRail(track.color, coloredStart, bottom)
      let coloredEnd = top
      for (const [start, end] of (coloredRailSpans.get(track.color) ?? []).sort((a, b) => a[0] - b[0])) {
        if (start > coloredEnd) {
          rail(top, coloredEnd, track.color)
          rail(coloredEnd, start, remoteOnlyColor)
          top = start
        }
        coloredEnd = Math.max(coloredEnd, end)
      }
      rail(top, coloredEnd, track.color)
      top = coloredEnd
    }
    rail(top, bottom, edgeColor(track.color, hasRemoteOnly))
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
      if (stroke.color !== remoteOnlyColor) stroke.color = displayColors[stroke.color]
      if (stroke.fromColor !== undefined && stroke.fromColor !== remoteOnlyColor) {
        stroke.fromColor = displayColors[stroke.fromColor]
      }
    }
  }
  const connectorIndex = strokeIndex(connectors.sort((a, b) => topOf(a) - topOf(b)))
  const indexes = vertical.map(strokes => strokeIndex(strokes.sort((a, b) => a.y1 - b.y1)))
  const size = { x: laneX(Math.max(0, laneCount - 1)) + lanePitch, y: previousBottom + rowPitch }

  function view(bounds: GraphBounds): GraphView {
    const visibleNodes: GraphNode[] = []
    const strokes: GraphStroke[] = []
    const firstLane = Math.max(0, Math.floor((bounds.left - graphOrigin.x) / lanePitch))
    const lastLane = Math.min(laneCount - 1, Math.ceil((bounds.right - graphOrigin.x) / lanePitch))
    for (let lane = firstLane; lane <= lastLane; lane++) {
      const items = byLane[lane]
      for (let index = atOrBelow(items, bounds.top, node => node.y); index < items.length && items[index].y <= bounds.bottom; index++) {
        const node = items[index]
        if (node.x <= bounds.right + 25 && node.x + lanePitch >= bounds.left) visibleNodes.push(node)
      }
      visibleStrokes(indexes[lane], bounds, strokes)
    }
    visibleStrokes(connectorIndex, bounds, strokes)
    visibleNodes.sort((a, b) => a.y - b.y || a.x - b.x)
    return { nodes: visibleNodes, strokes }
  }

  function locate(key: string) { return key ? nodes[byOid.get(key) ?? -1] : undefined }
  function deletionBounds(key: string): (GraphBounds & { tip: Point }) | undefined {
    const tip = locate(key)
    if (!tip) return
    const bounds = { left: tip.x, right: tip.x, top: tip.y, bottom: tip.y, tip: { x: tip.x, y: tip.y } }
    function include(left: number, right: number, top: number, bottom: number) {
      bounds.left = Math.min(bounds.left, left)
      bounds.right = Math.max(bounds.right, right)
      bounds.top = Math.min(bounds.top, top)
      bounds.bottom = Math.max(bounds.bottom, bottom)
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

  return { size, view, locate, deletionBounds }
}
