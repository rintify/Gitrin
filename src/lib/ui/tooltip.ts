import { overlayMotionDuration, reducedMotion } from './motion'
import { tooltipPosition } from './tooltipPosition'
import { disabledReasonAttribute } from './unavailable'

// Elements carry their full text in data-tooltip instead of title, so the OS
// tooltip never appears. The custom tooltip opens only while the pointer is on
// text that is visibly clipped, because otherwise it would repeat what is shown
// or describe a part of the element the pointer is not on. A control that is
// grayed out instead explains why it cannot be used, whether or not it is clipped.
export const tooltipAttribute = 'data-tooltip'
export const tooltipDelay = 200

/** True when the element's content is cut off by its own overflow box. */
export function isClipped(node: Element) {
  if (!(node instanceof HTMLElement)) return false
  const { clientWidth, scrollWidth, clientHeight, scrollHeight } = node
  if (scrollWidth <= clientWidth + 1 && scrollHeight <= clientHeight + 1) return false
  const style = getComputedStyle(node)
  return (scrollWidth > clientWidth + 1 && style.overflowX !== 'visible') ||
    (scrollHeight > clientHeight + 1 && style.overflowY !== 'visible')
}

/** The clipped box under the pointer, searched from the hovered element up to the tooltip owner. */
export function clippedUnderPointer(target: Element, owner: Element) {
  for (let node: Element | null = target; node; node = node.parentElement) {
    if (isClipped(node)) return node
    if (node === owner) return undefined
  }
  return undefined
}

/** Moves title attributes that were not authored as data-tooltip (rendered Markdown, SVG). */
function adoptTitles(from: Element | null) {
  for (let node = from; node; node = node.parentElement) {
    const title = node.getAttribute('title')
    if (title === null) continue
    node.removeAttribute('title')
    if (!node.hasAttribute(tooltipAttribute)) node.setAttribute(tooltipAttribute, title)
  }
}

export function installTooltips(doc: Document = document) {
  const tip = doc.createElement('div')
  tip.className = 'app-tooltip'
  tip.setAttribute('role', 'tooltip')
  tip.setAttribute('aria-hidden', 'true')
  tip.popover = 'manual'
  doc.body.append(tip)

  let source: Element | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let closing: ReturnType<typeof setTimeout> | undefined

  const duration = () => reducedMotion() ? 0 : overlayMotionDuration

  // Read when the delay ends, so the text matches the element's state at that moment.
  const textFor = (owner: Element, target: Element) => owner === target && target.hasAttribute(disabledReasonAttribute)
    ? target.getAttribute(disabledReasonAttribute)
    : isClipped(target) ? owner.getAttribute(tooltipAttribute) : null

  const show = (owner: Element, target: Element) => {
    const text = target.isConnected ? textFor(owner, target) : null
    if (!text) return
    clearTimeout(closing)
    tip.textContent = text
    // Re-entering the top layer keeps the tooltip above dialogs opened after it.
    if (tip.matches(':popover-open')) tip.hidePopover()
    tip.showPopover()
    tip.classList.remove('shown')
    const rect = target.getBoundingClientRect()
    const { left, top, placement } = tooltipPosition(rect, tip.getBoundingClientRect(),
      { width: doc.documentElement.clientWidth, height: doc.documentElement.clientHeight })
    tip.style.left = left + 'px'
    tip.style.top = top + 'px'
    tip.dataset.placement = placement
    tip.style.setProperty('--tooltip-duration', duration() + 'ms')
    void tip.offsetWidth
    tip.classList.add('shown')
  }

  const hide = () => {
    clearTimeout(timer)
    timer = undefined
    source = undefined
    if (!tip.classList.contains('shown')) {
      if (tip.matches(':popover-open')) tip.hidePopover()
      return
    }
    tip.classList.remove('shown')
    clearTimeout(closing)
    closing = setTimeout(() => { if (!tip.classList.contains('shown')) tip.hidePopover() }, duration())
  }

  doc.addEventListener('pointerover', event => {
    const target = event.target instanceof Element ? event.target : null
    adoptTitles(target)
    const blocked = target?.closest(`[${disabledReasonAttribute}]`)
    const owner = blocked ?? target?.closest(`[${tooltipAttribute}]`)
    const next = !target || !owner || event.pointerType === 'touch' ? undefined
      : blocked ?? clippedUnderPointer(target, owner)
    if (next === source) return
    hide()
    if (!next || !owner) return
    source = next
    timer = setTimeout(() => { timer = undefined; if (source === next) show(owner, next) }, tooltipDelay)
  }, { passive: true })

  doc.addEventListener('pointerout', event => {
    if (source && !(event.relatedTarget instanceof Node)) hide()
  }, { passive: true })

  for (const type of ['pointerdown', 'keydown', 'wheel', 'scroll'] as const) {
    doc.addEventListener(type, () => { if (source || tip.classList.contains('shown')) hide() }, { capture: true, passive: true })
  }
  doc.defaultView?.addEventListener('blur', hide)
}
