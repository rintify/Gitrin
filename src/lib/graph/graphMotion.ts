import { graphNodeKey, type GraphNode, type GraphStroke, type GraphView } from './graph.ts'
import { sharedSpans, strokeSpan, tracePaths } from './graphTrace.ts'
import type { Point } from './graphViewport.ts'

export type RenderedNode = GraphNode & { opacity?: number; scale?: number; leaving?: boolean }
export type RenderedStroke = GraphStroke & { opacity?: number; drawn?: number; backwards?: boolean; dimmedMix?: number }
export interface GraphFrame { nodes: RenderedNode[]; strokes: RenderedStroke[] }

const clamp = (n: number) => Math.max(0, Math.min(1, n))
const mix = (a: number, b: number, t: number) => a + (b - a) * t
export const graphTransitionDuration = 300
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

function moveStroke(old: RenderedStroke, next: GraphStroke, t: number): RenderedStroke {
  const frame: RenderedStroke = {
    ...next,
    x1: mix(old.x1, next.x1, t), y1: mix(old.y1, next.y1, t),
    x2: mix(old.x2, next.x2, t), y2: mix(old.y2, next.y2, t),
    opacity: mix(old.opacity ?? 1, 1, t),
  }
  const fromDimmed = old.dimmedMix ?? Number(!!old.dimmed)
  const toDimmed = Number(!!next.dimmed)
  if (fromDimmed !== toDimmed && t < 1) frame.dimmedMix = mix(fromDimmed, toDimmed, t)
  if (old.controls && next.controls) frame.controls = [
    mixPoint(old.controls[0], next.controls[0], t), mixPoint(old.controls[1], next.controls[1], t),
  ]
  return frame
}

// Adjacent fragments of one rail share a stroke so round caps do not darken the join.
function appendTrace(strokes: RenderedStroke[], trace: RenderedStroke[], kept?: RenderedStroke) {
  for (const piece of trace) {
    if (kept && kept.dimmedMix === undefined && (kept.opacity ?? 1) === (piece.opacity ?? 1)
      && kept.dimmed === piece.dimmed && kept.dashed === piece.dashed && kept.color === piece.color
      && kept.removing === piece.removing) {
      if (piece.x2 === kept.x1 && piece.y2 === kept.y1) {
        kept.x1 = piece.x1
        kept.y1 = piece.y1
        continue
      }
      if (piece.x1 === kept.x2 && piece.y1 === kept.y2) {
        kept.x2 = piece.x2
        kept.y2 = piece.y2
        continue
      }
    }
    strokes.push(piece)
  }
}

/** Match only the worker's buffered viewport. A pan can replace that slice during a transition. */
export function graphTransition(frame: GraphFrame, to: GraphView, pushedNodes?: ReadonlyMap<string, number>) {
  const from = {
    nodes: frame.nodes.filter(node => node.opacity !== 0),
    strokes: frame.strokes.filter(stroke => stroke.opacity !== 0 && stroke.drawn !== 0),
  }
  const nodeChanges = matchItems<RenderedNode, string>(from.nodes, to.nodes, graphNodeKey,
    (old, next) => shifted(old, next) || (old.opacity ?? 1) !== 1 || (old.scale ?? 1) !== 1)
  const edgeChanges = matchItems<RenderedStroke, string>(from.strokes, to.strokes, stroke => stroke.id, strokeChanged)
  if (!nodeChanges.size && !edgeChanges.size) return

  const foldOrigins = new Map(from.nodes.flatMap(node => node.fold ? [[node.fold.id, node] as const] : []))
  const folding = !!pushedNodes || to.nodes.some(node => node.fold && nodeChanges.entering.has(graphNodeKey(node)))
    || from.nodes.some(node => node.fold && nodeChanges.leaving.has(graphNodeKey(node)))
  const oldStrokes = new Map(from.strokes.map(stroke => [stroke.id, stroke]))
  const oldStable = new Map<string, [number, number]>()
  const newStable = new Map<string, [number, number]>()
  const matchSpan = sharedSpans(from, to)
  let adding = !folding && (nodeChanges.entering.size > 0 || edgeChanges.entering.size > 0)
  let removing = !folding && (nodeChanges.leaving.size > 0 || edgeChanges.leaving.size > 0)
  const toNodes = new Map(to.nodes.map(node => [graphNodeKey(node), node]))
  let moving = [...nodeChanges.moving].some(([key, node]) => {
    const target = toNodes.get(key)
    return target && shifted(node, target)
  })
  const keptStrokes = new Map<string, [RenderedStroke, GraphStroke]>()
  for (const next of to.strokes) {
    const old = oldStrokes.get(next.id)
    if (!old) continue
    if ((old.drawn ?? 1) < 1) {
      adding ||= !folding
      continue
    }
    const [a, b] = folding || !edgeChanges.moving.has(next.id) ? [[0, 1], [0, 1]] as const : matchSpan(old, next)
    oldStable.set(old.id, [...a])
    newStable.set(next.id, [...b])
    removing ||= a[0] > 0 || a[1] < 1
    adding ||= b[0] > 0 || b[1] < 1
    const previous = strokeSpan(old, [...a])
    const target = strokeSpan(next, [...b])
    moving ||= previous.x1 !== target.x1 || previous.y1 !== target.y1 || previous.x2 !== target.x2 || previous.y2 !== target.y2
      || !!(previous.controls && target.controls && previous.controls.some((p, i) => shifted(p, target.controls![i])))
    keptStrokes.set(next.id, [previous, target])
  }

  const sharedNodes = new Set(to.nodes.map(graphNodeKey).filter(key => !nodeChanges.entering.has(key)))
  const incoming = adding ? tracePaths(to, newStable, sharedNodes) : undefined
  const outgoing = removing ? tracePaths(from, oldStable, sharedNodes) : undefined
  const layoutStart = removing && (moving || adding) ? adding ? .33 : .58 : 0
  const layoutEnd = adding && (moving || removing) ? removing ? .67 : .42 : 1
  const removeEnd = layoutStart || 1
  const addStart = layoutEnd === 1 ? 0 : layoutEnd

  return (view: GraphView, progress: number): GraphFrame => {
    if (progress >= 1) return view
    if (progress <= 0 && view === to) {
      // A new layout may interrupt the animation. Preserve the exact pixels
      // that were being displayed until the replacement starts moving.
      const nodes = from.nodes.map(node => nodeChanges.leaving.has(graphNodeKey(node)) ? { ...node, leaving: true } : node)
      return { nodes, strokes: from.strokes }
    }
    const movement = ease(clamp((progress - layoutStart) / (layoutEnd - layoutStart)))
    const growing = ease(clamp((progress - addStart) / (1 - addStart)))
    const shrinking = ease(clamp(1 - progress / removeEnd))
    const nodes: RenderedNode[] = view.nodes.map(node => {
      const key = graphNodeKey(node)
      const old = nodeChanges.moving.get(key)
      if (old) return { ...node, ...mixPoint(old, node, movement),
        opacity: mix(old.opacity ?? 1, 1, ease(progress)), scale: mix(old.scale ?? 1, 1, ease(progress)) }
      if (!nodeChanges.entering.has(key)) return node
      const origin = node.foldedIn && foldOrigins.get(node.foldedIn)
      const amount = folding ? movement : ease(clamp(incoming?.node(key, growing) ?? growing))
      return { ...node, ...(origin ? mixPoint(origin, node, movement) : {}), opacity: amount, scale: amount }
    })
    const strokes: RenderedStroke[] = []
    const displayed = new Map<string, RenderedStroke>()
    for (const stroke of view.strokes) {
      const kept = keptStrokes.get(stroke.id)
      if (kept) {
        const [previous, target] = kept
        if (previous.x1 !== previous.x2 || previous.y1 !== previous.y2 || target.x1 !== target.x2 || target.y1 !== target.y2) {
          const current = edgeChanges.moving.has(stroke.id) ? moveStroke(previous, target, movement) : stroke
          strokes.push(current)
          if (current !== stroke) displayed.set(stroke.id, current)
        }
      }
      const newStroke = edgeChanges.entering.has(stroke.id)
      if (incoming) {
        const old = oldStrokes.get(stroke.id)
        const trace = incoming.strokes(stroke, growing)
        if (old?.drawn !== undefined && trace[0]?.drawn !== undefined) {
          const [sample] = trace
          strokes.push({ ...moveStroke(old, sample, movement), backwards: old.backwards ?? sample.backwards,
            drawn: mix(old.drawn, 1, sample.drawn!) })
        } else if (growing > 0) appendTrace(strokes, trace, displayed.get(stroke.id))
        else strokes.push(...trace)
      }
      if (!kept) {
        if (folding && newStroke) strokes.push({ ...stroke, opacity: movement })
        else if (!newStroke && !oldStrokes.has(stroke.id)) strokes.push(stroke)
      }
    }
    for (const [key, node] of nodeChanges.leaving) {
      const destination = pushedNodes?.get(key)
      const amount = folding ? 1 - movement
        : ease(clamp(outgoing?.node(key, shrinking) ?? shrinking))
      if (amount > 0 || destination !== undefined) nodes.push({ ...node, leaving: true,
        y: destination === undefined ? node.y : mix(node.y, destination, movement),
        opacity: (node.opacity ?? 1) * (destination === undefined ? amount : 1),
        scale: (node.scale ?? 1) * (destination === undefined ? amount : 1),
      })
    }
    if (outgoing && shrinking > 0) {
      for (const stroke of from.strokes) {
        if ((stroke.drawn ?? 1) < 1 && !edgeChanges.leaving.has(stroke.id)) continue
        appendTrace(strokes, outgoing.strokes(stroke, shrinking), displayed.get(stroke.id))
      }
    } else if (folding) {
      for (const stroke of edgeChanges.leaving.values()) strokes.push({ ...stroke, opacity: (stroke.opacity ?? 1) * (1 - movement) })
    }
    return { nodes, strokes }
  }
}
