export type CopyText = (value: string, label: string, event?: ClipboardEvent) => void

export function copyShortcut(event: KeyboardEvent) {
  return (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey &&
    event.key.toLowerCase() === 'c' && window.getSelection()?.isCollapsed !== false
}

export function replaceClipboardText(event: ClipboardEvent, value: string) {
  if (!event.clipboardData) return false
  event.clipboardData.setData('text/plain', value)
  event.preventDefault()
  return true
}

export function copyMenuItem(value: string, label: string, copy?: CopyText, keyboard = true) {
  return {
    label: label + 'をコピー', icon: 'copy', disabled: !copy,
    copy: copy && keyboard ? { value, label } : undefined,
    action: () => copy?.(value, label),
  }
}

export function copyFilePath(path: string, copy?: CopyText) {
  const label = '相対パス'
  return {
    'data-copy-value': copy ? path : undefined,
    'data-copy-label': copy ? label : undefined,
    oncopy: (event: ClipboardEvent) => copy?.(path, label, event),
    keydown(event: KeyboardEvent) {
      if (!copy || !copyShortcut(event)) return false
      event.preventDefault()
      copy(path, label)
      return true
    },
  }
}
