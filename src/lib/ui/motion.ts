import { tick } from 'svelte'
import { cubicOut, quadOut } from 'svelte/easing'
import { fade, fly, slide } from 'svelte/transition'

export const motionDuration = 160
export const overlayMotionDuration = 80
export const reducedMotion = () => matchMedia('(prefers-reduced-motion: reduce)').matches
const duration = () => reducedMotion() ? 0 : motionDuration

export const fadeView = (node: Element) => fade(node, { duration: duration() })
export const slideView = (node: Element) => slide(node, { duration: duration() })
export const flyView = (node: Element, { x = 0, y = 0 } = {}) => fly(node, { x, y, duration: duration() })

export function swipeRows(nodes: readonly HTMLElement[], total: number, direction: 'in' | 'out',
  height?: number) {
  const gaps = Math.max(0, nodes.length - 1)
  const stagger = Math.min(35, total * .4 / Math.max(1, gaps))
  const duration = total - gaps * stagger
  const shown = { transform: 'translateX(0)', opacity: 1, ...(height === undefined ? {} : { height: height + 'px' }) }
  const hidden = { transform: 'translateX(100%)', opacity: 0, ...(height === undefined ? {} : { height: '0px' }) }
  const entering = direction === 'in'
  return nodes.map((node, index) => node.animate(entering ? [hidden, shown] : [shown, hidden], {
    duration, delay: index * stagger, easing: entering ? 'ease-out' : 'ease-in', fill: 'both',
  }))
}

export const scaleOverlay = (_node: Element) => ({
  duration: reducedMotion() ? 0 : overlayMotionDuration,
  // Keep the overlay opaque enough to see it shrink during the outro.
  css: (t: number) => `transform: scale(${quadOut(t)}); opacity: ${cubicOut(t)}`,
})

// Use a still frame for data changes in virtual lists and canvases. The live
// view keeps its DOM, focus and scroll state while the old pixels fade away.
export function createViewCrossfade({ reveal = false } = {}) {
  let frame: HTMLElement | undefined
  let request = 0

  return (region: HTMLElement | undefined, view: HTMLElement | undefined, update?: () => void, incomingOnly = false) => {
    const current = ++request
    if (!region || !view || reducedMotion() || !view.getClientRects().length || getComputedStyle(view).visibility === 'hidden') {
      frame?.remove()
      frame = undefined
      update?.()
      return
    }

    if (incomingOnly) {
      frame?.remove()
      frame = undefined
      update?.()
      void tick().then(() => {
        if (current === request && view.isConnected) view.animate([{ opacity: 0 }, { opacity: 1 }], { duration: motionDuration, easing: 'ease-out' })
      })
      return
    }
    const previous = view.cloneNode(true) as HTMLElement
    previous.classList.add('motion-frame')
    previous.inert = true
    previous.setAttribute('aria-hidden', 'true')
    const originalNodes = [view, ...view.querySelectorAll<HTMLElement>('*')]
    const copiedNodes = [previous, ...previous.querySelectorAll<HTMLElement>('*')]
    const positions: { node: HTMLElement; top: number; left: number }[] = []
    for (const [index, node] of originalNodes.entries()) {
      const copy = copiedNodes[index]
      copy.removeAttribute('id')
      // A transition frame must not uncheck the live radio button when it enters the document.
      if (copy instanceof HTMLInputElement && copy.type === 'radio') copy.removeAttribute('name')
      if (node instanceof HTMLCanvasElement && copy instanceof HTMLCanvasElement && node.width && node.height) {
        copy.getContext('2d')?.drawImage(node, 0, 0)
      }
      if (node.scrollTop || node.scrollLeft) positions.push({ node: copy, top: node.scrollTop, left: node.scrollLeft })
    }
    update?.()
    void tick().then(() => {
      if (current !== request || !region.isConnected) return
      frame?.remove()
      frame = previous
      region.append(previous)
      for (const { node, top, left } of positions) {
        node.scrollTop = top
        node.scrollLeft = left
      }
      const keyframes = reveal
        ? [{ maskPosition: 'center bottom' }, { maskPosition: 'center top' }]
        : [{ opacity: 1 }, { opacity: 0 }]
      if (reveal) {
        // Blend only along the moving boundary so two sets of text stay legible.
        previous.style.maskImage = 'linear-gradient(transparent calc(50% - 1px), black calc(50% + 1px))'
        previous.style.maskSize = '100% calc(200% + 2px)'
        previous.style.maskRepeat = 'no-repeat'
      }
      const animation = previous.animate(keyframes, { duration: motionDuration, easing: 'ease-out' })
      animation.onfinish = animation.oncancel = () => {
        previous.remove()
        if (frame === previous) frame = undefined
      }
    })
  }
}
