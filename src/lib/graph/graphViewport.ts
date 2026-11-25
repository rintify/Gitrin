export interface Point { x: number; y: number }
export interface Camera extends Point { scale: number }

export const graphOrigin = { x: 91, y: 76 }
export const lanePitch = 250
export const rowPitch = 68
export const initialCamera: Camera = { x: 0, y: 0, scale: 1 }

export function zoomCamera(camera: Camera, from: Point, to: Point, factor: number): Camera {
  const scale = Math.max(.22, Math.min(2.4, camera.scale * factor))
  const ratio = scale / camera.scale
  return { x: to.x - (from.x - camera.x) * ratio, y: to.y - (from.y - camera.y) * ratio, scale }
}

export function midpoint(a: Point, b: Point): Point {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
}

/** Fit a graph control within the padded strip beside the detail panel. */
export function panelPanOffset(left: number, controlWidth: number, availableWidth: number): number {
  const padding = 16
  const center = availableWidth / 2
  const radius = Math.max(0, availableWidth * .125 - padding)
  const firstLeft = center - radius
  const lastLeft = Math.max(firstLeft, center + radius - controlWidth)
  return Math.max(firstLeft, Math.min(lastLeft, left)) - left
}
