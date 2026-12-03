function ownsHorizontalScroll(event: WheelEvent, area: HTMLElement) {
  for (const item of event.composedPath()) {
    if (item === area) break
    if (!(item instanceof Element)) continue
    if (item.matches('[data-wheel-scroll], input, textarea') ||
      (item instanceof HTMLElement && item.isContentEditable)) return true
    if (item.scrollWidth > item.clientWidth + 1 &&
      /^(auto|scroll|overlay)$/.test(getComputedStyle(item).overflowX)) return true
  }
  return false
}

export function horizontalTabSwipe(area: HTMLElement, { enabled, navigate }: {
  enabled: () => boolean; navigate: (direction: -1 | 1) => void
}) {
  let lastHorizontal = -Infinity
  let distance = 0
  let peak = 0
  let tail = 0
  let switched = false

  function wheel(event: WheelEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || !enabled()) return
    const mode = event.deltaMode
    const delta = event.deltaX * (mode === 1 ? 16 : mode === 2 ? area.clientWidth : 1)
    if (!delta || Math.abs(event.deltaX) <= Math.abs(event.deltaY)) return
    const direction = delta < 0 ? -1 : 1
    const magnitude = Math.abs(delta)
    const sameBurst = event.timeStamp - lastHorizontal < 100 && Math.sign(distance) === direction
    // A fresh swipe can accelerate while the previous one is still sending momentum events.
    const accelerating = tail > 0 && magnitude >= Math.max(tail * 2, tail + 6)
    const continuing = sameBurst && !(switched && accelerating)

    if (continuing && switched) {
      lastHorizontal = event.timeStamp
      peak = Math.max(peak, magnitude)
      if (magnitude <= peak / 2) tail = tail ? Math.min(tail, magnitude) : magnitude
      event.preventDefault()
      event.stopPropagation()
      return
    }
    if (event.defaultPrevented || ownsHorizontalScroll(event, area) ||
      document.querySelector('dialog[open], .menu-panel:not([inert])')) {
      lastHorizontal = -Infinity
      return
    }

    lastHorizontal = event.timeStamp
    if (!continuing) {
      distance = 0
      peak = 0
      tail = 0
    }
    distance += delta
    peak = Math.max(peak, magnitude)
    switched = Math.abs(distance) >= 12
    event.preventDefault()
    if (switched) navigate(direction)
  }

  area.addEventListener('wheel', wheel, { capture: true, passive: false })
  return { destroy: () => area.removeEventListener('wheel', wheel, true) }
}
