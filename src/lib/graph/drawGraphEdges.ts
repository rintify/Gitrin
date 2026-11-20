import { graphColor, mergeArrowHalfHeight, type GraphStroke } from './graph'
import type { Camera } from './graphViewport'

export function drawGraphEdges(canvas: HTMLCanvasElement, dimmedCanvas: HTMLCanvasElement,
  deletionCanvas: HTMLCanvasElement | undefined, strokes: GraphStroke[], width: number, height: number, camera: Camera) {
  const normal = canvas.getContext('2d')
  const dimmed = dimmedCanvas.getContext('2d')
  const highlight = deletionCanvas?.getContext('2d')
  if (!normal || !dimmed) return
  const ratio = window.devicePixelRatio || 1
  const w = Math.round(width * ratio)
  const h = Math.round(height * ratio)
  for (const context of highlight ? [normal, dimmed, highlight] : [normal, dimmed]) {
    if (context.canvas.width !== w) context.canvas.width = w
    if (context.canvas.height !== h) context.canvas.height = h
    context.resetTransform()
    context.clearRect(0, 0, w, h)
    context.setTransform(camera.scale * ratio, 0, 0, camera.scale * ratio, camera.x * ratio, camera.y * ratio)
    context.lineWidth = context === highlight ? 3.2 : 1.9
    context.lineCap = 'round'
    context.lineJoin = 'round'
  }
  const removalColor = highlight && deletionCanvas
    ? getComputedStyle(deletionCanvas).getPropertyValue('--deletion-color').trim() : ''
  const contextFor = (stroke: GraphStroke) => stroke.removing && highlight ? highlight : stroke.dimmed ? dimmed : normal
  const vertical = strokes.filter(stroke => stroke.x1 === stroke.x2 && stroke.arrow === undefined)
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
    context.setLineDash(stroke.dashed ? dashedLine : solidLine)
    context.strokeStyle = context === highlight ? removalColor : graphColor(stroke.color)
    line(context, stroke.x1, stroke.y1, stroke.x2, stroke.y2)
  }
  for (const stroke of strokes) {
    const { x1, y1, x2, y2, color, fromColor, arrow, doubleArrow, controls } = stroke
    if (x1 === x2 && arrow === undefined) continue
    const context = contextFor(stroke)
    context.setLineDash(stroke.dashed ? dashedLine : solidLine)
    const strokeColor = context === highlight ? removalColor : graphColor(color)
    context.strokeStyle = strokeColor
    if (fromColor !== undefined && context !== highlight) {
      const gradient = context.createLinearGradient(x1, y1, x2, y2)
      gradient.addColorStop(.25, graphColor(fromColor))
      gradient.addColorStop(1, graphColor(color))
      context.strokeStyle = gradient
    }
    if (controls) {
      const [a, b] = controls
      context.beginPath()
      context.moveTo(x1, y1)
      context.bezierCurveTo(a.x, a.y, b.x, b.y, x2, y2)
      context.stroke()
      continue
    }
    const direction = Math.sign(x2 - x1)
    const arrowSpacing = doubleArrow ? 12 : 0
    const shaftEnd = arrow ? x2 - direction * (6 + arrowSpacing) : x2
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
        const tail = tip - direction * 13
        context.beginPath()
        context.moveTo(tip, y2)
        context.lineTo(tail, y2 - mergeArrowHalfHeight)
        context.lineTo(tip - direction * 9, y2)
        context.lineTo(tail, y2 + mergeArrowHalfHeight)
        context.closePath()
        context.fill()
      }
    }
  }
}
