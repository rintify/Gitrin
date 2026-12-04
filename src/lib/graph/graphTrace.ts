import { graphNodeKey, type GraphView, type GraphStroke } from './graph.ts'
import { atOrBelow, type Point } from './graphViewport.ts'
import { MinHeap } from './minHeap.ts'
import type { RenderedStroke } from './graphMotion.ts'

type Span = [number, number]
const full: Span = [0, 1]
const pointKey = ({ x, y }: Point) => x + ',' + y
const ends = (s: GraphStroke): [Point, Point] => [{ x: s.x1, y: s.y1 }, { x: s.x2, y: s.y2 }]
const straight = (s: GraphStroke) => !s.controls && !s.arrow
const along = (s: GraphStroke, t: number): Point => ({
  x: s.x1 + (s.x2 - s.x1) * t, y: s.y1 + (s.y2 - s.y1) * t,
})
const fraction = (s: GraphStroke, p: Point) =>
  s.x1 === s.x2 ? (p.y - s.y1) / (s.y2 - s.y1) : (p.x - s.x1) / (s.x2 - s.x1)

export function strokeSpan<T extends GraphStroke>(stroke: T, [start, end]: Span): T {
  if (start === 0 && end === 1) return stroke
  const a = along(stroke, start)
  const b = along(stroke, end)
  return { ...stroke, x1: a.x, y1: a.y, x2: b.x, y2: b.y }
}

function axisIndex<T>(items: Iterable<T>, point: (item: T) => Point) {
  function group(axis: 'x' | 'y', along: 'x' | 'y') {
    const lines = new Map<number, T[]>()
    for (const item of items) {
      const key = point(item)[axis]
      const line = lines.get(key) ?? []
      line.push(item)
      lines.set(key, line)
    }
    for (const line of lines.values()) line.sort((a, b) => point(a)[along] - point(b)[along])
    return lines
  }
  const vertical = group('x', 'y')
  const horizontal = group('y', 'x')
  return (stroke: GraphStroke) => {
    const upright = stroke.x1 === stroke.x2
    const line = (upright ? vertical.get(stroke.x1) : horizontal.get(stroke.y1)) ?? []
    const coordinate = (item: T) => point(item)[upright ? 'y' : 'x']
    const [a, b] = upright ? [stroke.y1, stroke.y2] : [stroke.x1, stroke.x2]
    const min = Math.min(a, b)
    const max = Math.max(a, b)
    const result: T[] = []
    for (let i = atOrBelow(line, min, coordinate); i < line.length && coordinate(line[i]) <= max; i++) result.push(line[i])
    return result
  }
}

function anchors(view: GraphView) {
  const points = new Map<string, Point>()
  for (const node of view.nodes) points.set('node:' + graphNodeKey(node), node)
  for (const stroke of view.strokes) {
    if (straight(stroke)) continue
    const [a, b] = ends(stroke)
    points.set(stroke.id + ':start', a)
    if (((stroke as RenderedStroke).drawn ?? 1) === 1) points.set(stroke.id + ':end', b)
  }
  return points
}

/** Match the shared part of a rail, allowing the rest to grow past its old tip. */
export function sharedSpans(before: GraphView, after: GraphView) {
  const oldAnchors = anchors(before)
  const nextAnchors = anchors(after)
  const onLine = axisIndex([...oldAnchors], ([, point]) => point)
  return (old: GraphStroke, next: GraphStroke): [Span, Span] => {
    if (!straight(old) || !straight(next)) return [full, full]
    if ((old.x1 === old.x2) !== (next.x1 === next.x2)) return [full, full]
    const axis = next.x1 === next.x2 ? 'x' : 'y'
    const pairs: [number, number][] = []
    for (const [key, oldPoint] of onLine(old)) {
      const newPoint = nextAnchors.get(key)
      if (!newPoint || newPoint[axis] !== next[axis === 'x' ? 'x1' : 'y1']) continue
      const t = fraction(next, newPoint)
      if (t >= 0 && t <= 1) pairs.push([fraction(old, oldPoint), t])
    }
    if (!pairs.length) return [full, full]
    pairs.sort(([a], [b]) => a - b)
    const [a, b] = pairs[0]
    const [c, d] = pairs[pairs.length - 1]
    if (b > d) return [full, full]
    // Preserve an end without a named anchor when it kept its distance from
    // the closest named point, as can happen at a style boundary.
    const length = (s: GraphStroke) => Math.hypot(s.x2 - s.x1, s.y2 - s.y1)
    const oldLength = length(old)
    const nextLength = length(next)
    const sameStart = Math.abs(a * oldLength - b * nextLength) < 1e-6
    const sameEnd = Math.abs((1 - c) * oldLength - (1 - d) * nextLength) < 1e-6
    return [[sameStart ? 0 : a, sameEnd ? 1 : c], [sameStart ? 0 : b, sameEnd ? 1 : d]]
  }
}

interface Vertex {
  point: Point
  distance: number
  edges: [Vertex, number][]
}
interface Segment {
  from: Vertex
  to: Vertex
  span: Span
  length: number
}

function curveLength(stroke: GraphStroke) {
  const [a, b] = ends(stroke)
  const points = stroke.controls ? [a, ...stroke.controls, b] : [a, b]
  return points.slice(1).reduce((sum, p, i) => sum + Math.hypot(p.x - points[i].x, p.y - points[i].y), 0)
}

/** Measure the changed paths from the surviving line and node junctions. */
export function tracePaths(view: { nodes: GraphView['nodes']; strokes: RenderedStroke[] }, stable: ReadonlyMap<string, Span>, sharedNodes: ReadonlySet<string>) {
  const vertices = new Map<string, Vertex>()
  const queue = new MinHeap<{ vertex: Vertex; distance: number }>(entry => entry.distance)
  function vertex(point: Point) {
    const key = pointKey(point)
    const found = vertices.get(key)
    if (found) return found
    const added: Vertex = { point, distance: Infinity, edges: [] }
    vertices.set(key, added)
    return added
  }
  function visit(vertex: Vertex, distance: number) {
    if (distance >= vertex.distance) return
    vertex.distance = distance
    queue.push({ vertex, distance })
  }
  function connect(from: Vertex, to: Vertex, length: number) {
    from.edges.push([to, length])
    to.edges.push([from, length])
  }
  function traverse() {
    for (let entry = queue.pop(); entry; entry = queue.pop()) {
      if (entry.distance !== entry.vertex.distance) continue
      for (const [next, length] of entry.vertex.edges) visit(next, entry.distance + length)
    }
  }
  for (const node of view.nodes) {
    const at = vertex(node)
    if (sharedNodes.has(graphNodeKey(node))) visit(at, 0)
  }
  for (const stroke of view.strokes) {
    const [a, b] = ends(stroke)
    const drawn = stroke.drawn ?? 1
    if (drawn === 1 || !stroke.backwards) vertex(a)
    if (drawn === 1 || stroke.backwards) vertex(b)
    const span = stable.get(stroke.id)
    if (span && straight(stroke)) for (const t of span) vertex(along(stroke, t))
  }
  const onLine = axisIndex([...vertices.values()], v => v.point)
  const segments = new Map<string, Segment[]>()
  for (const stroke of view.strokes) {
    const span = stable.get(stroke.id)
    const [a, b] = ends(stroke)
    if (!straight(stroke)) {
      if (span) {
        visit(vertex(a), 0)
        visit(vertex(b), 0)
      } else {
        const drawn = stroke.drawn ?? 1
        const length = curveLength(stroke) * drawn
        // An interrupted curve has only one connected end until it is fully drawn.
        const openEnd: Vertex = { point: along(stroke, stroke.backwards ? 1 - drawn : drawn), distance: Infinity, edges: [] }
        const from = drawn < 1 && stroke.backwards ? openEnd : vertex(a)
        const to = drawn < 1 && !stroke.backwards ? openEnd : vertex(b)
        if (stroke.arrow) from.edges.push([to, length])
        else connect(from, to, length)
        segments.set(stroke.id, [{ from, to, span: full, length }])
      }
      continue
    }
    const points = onLine(stroke).map(v => ({ v, t: fraction(stroke, v.point) })).sort((a, b) => a.t - b.t)
    const length = curveLength(stroke)
    const pieces: Segment[] = []
    for (let i = 0; i < points.length; i++) {
      const { v: from, t: start } = points[i]
      if (span && start >= span[0] && start <= span[1]) visit(from, 0)
      const end = points[i + 1]?.t
      if (end === undefined || (span && start >= span[0] && end <= span[1])) continue
      const to = points[i + 1].v
      const size = (end - start) * length
      connect(from, to, size)
      pieces.push({ from, to, span: [start, end], length: size })
    }
    if (pieces.length) segments.set(stroke.id, pieces)
  }
  traverse()
  // A disconnected history starts at its oldest visible point.
  for (const v of [...vertices.values()].sort((a, b) => b.point.y - a.point.y)) {
    if (v.distance < Infinity) continue
    visit(v, 0)
    traverse()
  }
  const nodeTimes = new Map(view.nodes.map(node => [graphNodeKey(node), vertex(node).distance]))
  let pathLength = 0
  for (const stroke of view.strokes) {
    for (const { from, to, length } of segments.get(stroke.id) ?? []) {
      const start = stroke.arrow ? from.distance : Math.min(from.distance, to.distance)
      pathLength = Math.max(pathLength, start + length)
    }
  }
  const nodeDuration = pathLength * .18 || 1
  const budget = pathLength + nodeDuration
  return {
    node(key: string, progress: number) {
      return (progress * budget - (nodeTimes.get(key) ?? 0)) / nodeDuration
    },
    strokes(stroke: RenderedStroke, progress: number): RenderedStroke[] {
      const pieces = segments.get(stroke.id)
      if (!pieces) return []
      const time = progress * budget
      if (!straight(stroke)) {
        const { from, to, length } = pieces[0]
        const backwards = !!stroke.controls && (stroke.backwards ?? (stroke.drawn === undefined && to.distance < from.distance))
        const distance = backwards ? to.distance : from.distance
        return [{ ...stroke, backwards, drawn: (stroke.drawn ?? 1) * Math.max(0, Math.min(1, (time - distance) / length)) }]
      }
      const ranges: Span[] = []
      for (const { from, to, span: [start, end], length } of pieces) {
        // Either end can be reached by another leg of the graph.
        const left = Math.max(0, Math.min(1, (time - from.distance) / length))
        const right = Math.max(0, Math.min(1, (time - to.distance) / length))
        if (left + right >= 1) ranges.push([start, end])
        else {
          if (left) ranges.push([start, start + left * (end - start)])
          if (right) ranges.push([end - right * (end - start), end])
        }
      }
      const runs: Span[] = []
      for (const range of ranges) {
        const last = runs.at(-1)
        if (last && last[1] === range[0]) last[1] = range[1]
        else runs.push(range)
      }
      return runs.map((span, i) => ({ ...strokeSpan(stroke, span), id: stroke.id + ':trace:' + i }))
    },
  }
}
