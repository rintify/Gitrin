import assert from 'node:assert/strict'
import test from 'node:test'
import { tooltipPosition } from './tooltipPosition.ts'

const rect = (left: number, top: number, width: number, height: number) =>
  ({ left, top, right: left + width, bottom: top + height, width, height }) as DOMRect
const viewport = { width: 800, height: 600 }

test('tooltip opens below its anchor when there is room', () => {
  assert.deepEqual(tooltipPosition(rect(100, 100, 50, 20), { width: 200, height: 30 }, viewport),
    { left: 100, top: 126, placement: 'below' })
})

test('tooltip flips above an anchor near the bottom edge', () => {
  assert.deepEqual(tooltipPosition(rect(100, 560, 50, 20), { width: 200, height: 30 }, viewport),
    { left: 100, top: 524, placement: 'above' })
})

test('tooltip stays inside the left and right edges', () => {
  assert.equal(tooltipPosition(rect(700, 100, 50, 20), { width: 300, height: 30 }, viewport).left, 492)
  assert.equal(tooltipPosition(rect(-20, 100, 50, 20), { width: 300, height: 30 }, viewport).left, 8)
})
