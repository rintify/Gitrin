import { graphColor, mergeArrowHalfHeight } from './graph'
import { mixPoint, type GraphFrame, type RenderedStroke } from './graphMotion'
import { branchArrow, type Camera } from './graphViewport'

/**
 * Draws edges into the normal, dimmed and deletion layers. When a glow canvas is
 * given, the finished normal layer is copied into it once per frame; the copy is
 * blurred by CSS on the GPU, so the glow costs no extra path rendering.
 */
export function drawGraphEdges(canvas: HTMLCanvasElement, dimmedCanvas: HTMLCanvasElement,
  deletionCanvas: HTMLCanvasElement | undefined, { nodes, strokes }: GraphFrame, width: number, height: number, camera: Camera,
  glowCanvas?: HTMLCanvasElement) {
  const normal = canvas.getContext('2d')
  const dimmed = dimmedCanvas.getContext('2d')
  const highlight = deletionCanvas?.getContext('2d')
  if (!normal || !dimmed) return
  const ratio = window.devicePixelRatio || 1
  const w = Math.round(width * ratio)
  const h = Math.round(height * ratio)
  const layers = highlight ? [normal, dimmed, highlight] : [normal, dimmed]
  for (const context of layers) {
    if (context.canvas.width !== w) context.canvas.width = w
    if (context.canvas.height !== h) context.canvas.height = h
    context.resetTransform()
    context.clearRect(0, 0, w, h)
    context.setTransform(camera.scale * ratio, 0, 0, camera.scale * ratio, camera.x * ratio, camera.y * ratio)
    context.lineWidth = context === highlight ? 3.2 : 2.1
    context.lineCap = 'round'
    context.lineJoin = 'round'
  }
  const removalColor = highlight && deletionCanvas
    ? getComputedStyle(deletionCanvas).getPropertyValue('--deletion-color').trim() : ''
  const transitioningDim = strokes.some(stroke => stroke.dimmedMix !== undefined)
  const dimmedRatio = transitioningDim
    ? Number(getComputedStyle(dimmedCanvas).opacity) / (Number(getComputedStyle(canvas).opacity) || 1)
    : 1
  const contextFor = (stroke: RenderedStroke) => stroke.removing && highlight ? highlight
    : stroke.dimmed && stroke.dimmedMix === undefined ? dimmed : normal
  const alphaFor = (stroke: RenderedStroke, context: CanvasRenderingContext2D) =>
    (stroke.opacity ?? 1) * (context === normal ? 1 - (stroke.dimmedMix ?? 0) * (1 - dimmedRatio) : 1)
  const vertical = strokes.filter(stroke => stroke.x1 === stroke.x2 && !stroke.controls && stroke.arrow === undefined && stroke.opacity !== 0)
  const dashedLine = [4, 4]
  const solidLine: number[] = []
  const gap = 3.6
  function line(context: CanvasRenderingContext2D, x1: number, y1: number, x2: number, y2: number) {
    context.beginPath()
    context.moveTo(x1, y1)
    context.lineTo(x2, y2)
    context.stroke()
  }
  for (const stroke of vertical) {
    const context = contextFor(stroke)
    context.globalAlpha = alphaFor(stroke, context)
    context.setLineDash(stroke.dashed ? dashedLine : solidLine)
    context.strokeStyle = context === highlight ? removalColor : graphColor(stroke.color)
    line(context, stroke.x1, stroke.y1, stroke.x2, stroke.y2)
  }
  for (const stroke of strokes) {
    const { color, fromColor, arrow, doubleArrow } = stroke
    const reversed = stroke.backwards && stroke.controls
    const [x1, y1, endX, y2] = reversed
      ? [stroke.x2, stroke.y2, stroke.x1, stroke.y1] : [stroke.x1, stroke.y1, stroke.x2, stroke.y2]
    const controls = reversed ? [reversed[1], reversed[0]] : stroke.controls
    const drawn = stroke.drawn ?? 1
    if (drawn <= 0 || stroke.opacity === 0 || (x1 === endX && !controls && arrow === undefined)) continue
    const x2 = x1 + (endX - x1) * drawn
    const context = contextFor(stroke)
    context.globalAlpha = alphaFor(stroke, context)
    context.setLineDash(stroke.dashed ? dashedLine : solidLine)
    const strokeColor = context === highlight ? removalColor : graphColor(color)
    context.strokeStyle = strokeColor
    if (fromColor !== undefined && context !== highlight) {
      const gradient = context.createLinearGradient(stroke.x1, stroke.y1, stroke.x2, stroke.y2)
      gradient.addColorStop(.25, graphColor(fromColor))
      gradient.addColorStop(1, graphColor(color))
      context.strokeStyle = gradient
    }
    if (controls) {
      const [a, b] = controls
      context.beginPath()
      context.moveTo(x1, y1)
      if (drawn === 1) context.bezierCurveTo(a.x, a.y, b.x, b.y, x2, y2)
      else {
        // Split the cubic at the moving tip, preserving the original curve.
        const first = mixPoint({ x: x1, y: y1 }, a, drawn)
        const middle = mixPoint(a, b, drawn)
        const last = mixPoint(b, { x: endX, y: y2 }, drawn)
        const second = mixPoint(first, middle, drawn)
        const tip = mixPoint(second, mixPoint(middle, last, drawn), drawn)
        context.bezierCurveTo(first.x, first.y, second.x, second.y, tip.x, tip.y)
      }
      context.stroke()
      continue
    }
    const direction = Math.sign(x2 - x1)
    const arrowScale = drawn === 1 ? 1 : Math.min(1, Math.abs(x2 - x1) / (doubleArrow ? 25 : 13))
    const arrowSpacing = doubleArrow ? 12 * arrowScale : 0
    const shaftEnd = arrow ? x2 - direction * (6 * arrowScale + arrowSpacing) : x2
    const left = Math.min(x1, shaftEnd)
    const right = Math.max(x1, shaftEnd)
    const crossings = vertical.filter(stroke => stroke.x1 > left + gap && stroke.x1 < right - gap
      && stroke.y1 < y1 && stroke.y2 > y1).map(stroke => stroke.x1).sort((a, b) => a - b)
    let start = left
    for (const crossing of crossings) {
      if (crossing - gap > start) line(context, start, y1, crossing - gap, y1)
      start = crossing + gap
    }
    if (start < right) line(context, start, y1, right, y1)
    if (arrow) {
      context.fillStyle = strokeColor
      for (const offset of doubleArrow ? [arrowSpacing, 0] : [0]) {
        const tip = x2 - direction * offset
        const tail = tip - direction * 13 * arrowScale
        context.beginPath()
        context.moveTo(tip, y2)
        context.lineTo(tail, y2 - mergeArrowHalfHeight * arrowScale)
        context.lineTo(tip - direction * 9 * arrowScale, y2)
        context.lineTo(tail, y2 + mergeArrowHalfHeight * arrowScale)
        context.closePath()
        context.fill()
      }
    }
  }
  // The SVG and the canvas are composited separately. Trim the rail to the
  // outside of the outline so their opacity does not accumulate at the join.
  const { halfWidth, tip, tail, notch, strokeWidth } = branchArrow
  const slope = (tail - notch) / halfWidth
  const tipTop = tip - strokeWidth / 2
  const notchBottom = notch + Math.hypot(1, slope) * strokeWidth / 2
  const cutout = new Path2D()
  for (const node of nodes) {
    if (!node.branch || node.opacity === 0) continue
    const { x, y } = node
    const scale = node.scale ?? 1
    cutout.moveTo(x - halfWidth * scale, y + tipTop * scale)
    cutout.lineTo(x + halfWidth * scale, y + tipTop * scale)
    cutout.lineTo(x + halfWidth * scale, y + (tail + notchBottom - notch) * scale)
    cutout.lineTo(x, y + notchBottom * scale)
    cutout.lineTo(x - halfWidth * scale, y + (tail + notchBottom - notch) * scale)
    cutout.closePath()
  }
  for (const context of layers) {
    context.globalCompositeOperation = 'destination-out'
    context.globalAlpha = 1
    context.fillStyle = '#000'
    context.fill(cutout)
    context.globalCompositeOperation = 'source-over'
  }
  const glow = glowCanvas?.getContext('2d')
  if (glow) {
    if (glow.canvas.width !== w) glow.canvas.width = w
    if (glow.canvas.height !== h) glow.canvas.height = h
    glow.resetTransform()
    glow.clearRect(0, 0, w, h)
    glow.drawImage(canvas, 0, 0)
  }
}
