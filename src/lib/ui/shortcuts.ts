const mac = navigator.platform.startsWith('Mac')
export const commandKeyLabel = mac ? '⌘' : 'Ctrl+'
const modifier = mac ? 'Meta' : 'Control'

export function commandShortcut(key: string) {
  const displayKey = key === 'Enter' ? key : key.toUpperCase()
  return {
    label: commandKeyLabel + displayKey,
    aria: modifier + '+' + displayKey,
    matches: (event: KeyboardEvent) => (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey) &&
      !event.altKey && !event.shiftKey && !event.isComposing && event.key.toLowerCase() === key.toLowerCase(),
  }
}

export const executeShortcut = commandShortcut('Enter')
export const copyCommand = commandShortcut('C')
