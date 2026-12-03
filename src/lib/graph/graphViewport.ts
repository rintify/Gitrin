export interface Point { x: number; y: number }
export interface Camera extends Point { scale: number }

export const graphOrigin = { x: 91, y: 76 }
export const lanePitch = 250
export const rowPitch = 68
export const branchLabelPitch = 20
export const branchArrow = { halfWidth: 7, tip: -7, tail: 7, notch: 3, strokeWidth: 1.5 }
export const initialCamera: Camera = { x: 0, y: 0, scale: 1 }

export function atOrBelow<T>(items: ArrayLike<T>, target: number, y: (item: T) => number) {
  let first = 0
  let end = items.length
  while (first < end) {
    const mid = (first + end) >>> 1
    if (y(items[mid]) < target) first = mid + 1
    else end = mid
  }
  return first
}

export function zoomCamera(camera: Camera, from: Point, to: Point, factor: number): Camera {
  const scale = Math.max(.22, Math.min(2.4, camera.scale * factor))
  const ratio = scale / camera.scale
  return { x: to.x - (from.x - camera.x) * ratio, y: to.y - (from.y - camera.y) * ratio, scale }
}

export function midpoint(a: Point, b: Point): Point {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
}

/** Move an item only as far as needed to reveal it. */
export function revealOffset(start: number, size: number, min: number, max: number): number {
  const lastStart = Math.max(min, max - size)
  return Math.max(min, Math.min(lastStart, start)) - start
}
