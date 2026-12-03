import { graphNodeKey, type GraphNode, type GraphStroke, type GraphView } from './graph.ts'
import type { Point } from './graphViewport.ts'

export type RenderedNode = GraphNode & { opacity?: number; leaving?: boolean }
export type RenderedStroke = GraphStroke & { opacity?: number; drawn?: number; dimmedMix?: number }
export interface GraphFrame { nodes: RenderedNode[]; strokes: RenderedStroke[] }

const clamp = (n: number) => Math.max(0, Math.min(1, n))
const mix = (a: number, b: number, t: number) => a + (b - a) * t
const ease = (t: number) => t * t * (3 - 2 * t)
export const mixPoint = (a: Point, b: Point, t: number) => ({ x: mix(a.x, b.x, t), y: mix(a.y, b.y, t) })

/** Keep the current frame aligned when the camera is rebased after a fold. */
export function shiftGraphFrame(frame: GraphFrame, y: number): GraphFrame {
  return {
    nodes: frame.nodes.map(node => ({ ...node, y: node.y + y })),
    strokes: frame.strokes.map(stroke => ({
      ...stroke, y1: stroke.y1 + y, y2: stroke.y2 + y,
      controls: stroke.controls && [
        { ...stroke.controls[0], y: stroke.controls[0].y + y },
        { ...stroke.controls[1], y: stroke.controls[1].y + y },
      ],
    })),
  }
}

function matchItems<T, K>(before: T[], after: T[], key: (item: T) => K, changed: (old: T, next: T) => boolean) {
  const leaving = new Map(before.map(item => [key(item), item]))
  const moving = new Map<K, T>()
  const entering = new Set<K>()
  for (const item of after) {
    const id = key(item)
    const old = leaving.get(id)
    if (old === undefined) entering.add(id)
    else if (changed(old, item)) moving.set(id, old)
    leaving.delete(id)
  }
  return { leaving, moving, entering, size: leaving.size + moving.size + entering.size }
}

const shifted = (a: Point, b: Point) => a.x !== b.x || a.y !== b.y

function strokeChanged(old: RenderedStroke, next: GraphStroke) {
  return old.x1 !== next.x1 || old.x2 !== next.x2 || old.y1 !== next.y1 || old.y2 !== next.y2
    || (old.opacity ?? 1) !== 1 || (old.drawn ?? 1) !== 1 || old.dimmedMix !== undefined || !!old.dimmed !== !!next.dimmed
    || !!(old.controls && next.controls && (shifted(old.controls[0], next.controls[0]) || shifted(old.controls[1], next.controls[1])))
}

/** Match only the worker's buffered viewport. A pan can replace that slice during a transition. */
export function graphTransition(from: GraphFrame, to: GraphView, pushedNodes?: ReadonlyMap<string, number>) {
  const nodeChanges = matchItems<RenderedNode, string>(from.nodes, to.nodes, graphNodeKey,
    (old, next) => shifted(old, next) || (old.opacity ?? 1) !== 1)
  const edgeChanges = matchItems<RenderedStroke, string>(from.strokes, to.strokes, stroke => stroke.id, strokeChanged)
  if (!nodeChanges.size && !edgeChanges.size) return

  const drawingMerge = to.strokes.some(stroke => stroke.reveal && (edgeChanges.entering.has(stroke.id)
    || (edgeChanges.moving.get(stroke.id)?.drawn ?? 1) < 1))
  const foldOrigins = new Map(from.nodes.flatMap(node => node.fold ? [[node.fold.id, node] as const] : []))
  // A new vertical span grows upwards from the branch, even while the parent itself moves.
  const origins = new Map<string, Point>()
  for (const node of to.nodes) {
    const old = nodeChanges.moving.get(graphNodeKey(node))
    if (old) origins.set(node.x + ',' + node.y, old)
  }
  const layoutPhase = drawingMerge ? .42 : 1
  return (view: GraphView, progress: number): GraphFrame => {
    if (progress >= 1) return view
    const movement = ease(clamp(progress / layoutPhase))
    const drawing = drawingMerge ? ease(clamp((progress - layoutPhase) / (1 - layoutPhase))) : 1
    const nodes: RenderedNode[] = view.nodes.map(node => {
      const key = graphNodeKey(node)
      const old = nodeChanges.moving.get(key)
      if (old) return { ...node, ...mixPoint(old, node, movement), opacity: mix(old.opacity ?? 1, 1, movement) }
      if (!nodeChanges.entering.has(key)) return node
      const origin = node.foldedIn && foldOrigins.get(node.foldedIn)
      return { ...node, ...(origin ? mixPoint(origin, node, movement) : {}), opacity: movement }
    })
    const strokes: RenderedStroke[] = view.strokes.map(stroke => {
      const old = edgeChanges.moving.get(stroke.id)
      if (!old && !edgeChanges.entering.has(stroke.id)) return stroke
      const frame: RenderedStroke = { ...stroke }
      if (old) {
        frame.x1 = mix(old.x1, stroke.x1, movement)
        frame.y1 = mix(old.y1, stroke.y1, movement)
        frame.x2 = mix(old.x2, stroke.x2, movement)
        frame.y2 = mix(old.y2, stroke.y2, movement)
        frame.opacity = mix(old.opacity ?? 1, 1, movement)
        const fromDimmed = old.dimmedMix ?? Number(!!old.dimmed)
        const toDimmed = Number(!!stroke.dimmed)
        if (fromDimmed !== toDimmed && movement < 1) frame.dimmedMix = mix(fromDimmed, toDimmed, movement)
        if (old.controls && stroke.controls) frame.controls = [
          mixPoint(old.controls[0], stroke.controls[0], movement), mixPoint(old.controls[1], stroke.controls[1], movement),
        ]
      } else if (stroke.x1 === stroke.x2) {
        const origin = origins.get(stroke.x2 + ',' + stroke.y2)
        frame.x1 = frame.x2 = mix(origin?.x ?? stroke.x2, stroke.x2, movement)
        frame.y1 = mix(origin?.y ?? stroke.y2, stroke.y1, movement)
        frame.y2 = mix(origin?.y ?? stroke.y2, stroke.y2, movement)
        frame.opacity = movement
      } else if (!stroke.reveal) frame.opacity = movement
      if (stroke.reveal && (!old || old.drawn !== undefined)) {
        const [start, end] = stroke.reveal
        frame.drawn = mix(old?.drawn ?? 0, 1, clamp((drawing - start) / (end - start)))
      }
      return frame
    })
    if (movement < 1 && view === to) {
      for (const [key, node] of nodeChanges.leaving) {
        const destination = pushedNodes?.get(key)
        nodes.push({ ...node, leaving: true,
          y: destination === undefined ? node.y : mix(node.y, destination, movement),
          opacity: (node.opacity ?? 1) * (destination === undefined ? 1 - movement : 1),
        })
      }
      for (const stroke of edgeChanges.leaving.values()) strokes.push({ ...stroke, opacity: (stroke.opacity ?? 1) * (1 - movement) })
    }
    return { nodes, strokes }
  }
}
