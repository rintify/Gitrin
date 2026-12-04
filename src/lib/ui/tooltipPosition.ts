const gap = 6
const margin = 8

/** Placement below the anchor, or above it when the viewport has no room below. */
export function tooltipPosition(anchor: DOMRect, size: { width: number; height: number },
  viewport: { width: number; height: number }) {
  const left = Math.min(Math.max(margin, anchor.left), Math.max(margin, viewport.width - margin - size.width))
  const below = anchor.bottom + gap
  const above = anchor.top - gap - size.height
  const top = below + size.height <= viewport.height - margin || above < margin ? below : above
  return { left, top, placement: top === below ? 'below' as const : 'above' as const }
}
