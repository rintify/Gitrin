import assert from 'node:assert/strict'
import { test } from 'node:test'
import { horizontalTabSwipe } from './horizontalTabSwipe.ts'

test('a new swipe in the same direction can interrupt a fading momentum tail', () => {
  const area = new EventTarget()
  const directions: number[] = []
  const originalDocument = Object.getOwnPropertyDescriptor(globalThis, 'document')
  Object.defineProperty(globalThis, 'document', {
    configurable: true,
    value: { querySelector: () => null },
  })
  const action = horizontalTabSwipe(area as unknown as HTMLElement, {
    enabled: () => true,
    navigate: direction => directions.push(direction),
  })

  let timeStamp = 0
  function swipe(deltas: number[]) {
    for (const deltaX of deltas) {
      timeStamp += 16
      const event = new Event('wheel', { cancelable: true })
      Object.defineProperties(event, {
        deltaX: { value: deltaX }, deltaY: { value: 0 }, deltaMode: { value: 0 },
        timeStamp: { value: timeStamp },
      })
      area.dispatchEvent(event)
    }
  }

  try {
    swipe([6, 10, 24, 16, 9, 6, 3, 2, 3])
    assert.deepEqual(directions, [1])

    swipe([5, 11, 18, 13, 7, 3])
    assert.deepEqual(directions, [1, 1])
  } finally {
    action.destroy()
    if (originalDocument) Object.defineProperty(globalThis, 'document', originalDocument)
    else Reflect.deleteProperty(globalThis, 'document')
  }
})
