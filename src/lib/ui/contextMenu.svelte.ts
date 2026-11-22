export function isContextMenuKey(event: KeyboardEvent) {
  return event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')
}

export function createContextMenu<T>() {
  let current = $state.raw<{ item: T; anchor: HTMLButtonElement; point?: { x: number; y: number } } | null>(null)

  function open(event: MouseEvent | KeyboardEvent, item: T, atPointer = event instanceof MouseEvent) {
    event.preventDefault()
    const anchor = event.currentTarget as HTMLButtonElement
    const point = atPointer && event instanceof MouseEvent ? { x: event.clientX, y: event.clientY } : undefined
    current = { item, anchor, point }
  }

  function close(restore = false) {
    const anchor = current?.anchor
    current = null
    if (restore) anchor?.focus({ preventScroll: true })
  }

  function toggle(
    event: MouseEvent | KeyboardEvent,
    item: T,
    { atPointer, beforeOpen }: { atPointer?: boolean; beforeOpen?: () => void } = {},
  ) {
    if (current?.anchor === event.currentTarget) {
      event.preventDefault()
      close(true)
      return
    }
    beforeOpen?.()
    open(event, item, atPointer)
  }

  return { get current() { return current }, open, close, toggle }
}
