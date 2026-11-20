import * as api from '../api'
import { copyMenuItem, type CopyText } from '../clipboard'
import type { MenuItem } from '../ui/MenuPanel.svelte'

const fileManager = navigator.platform.startsWith('Mac') ? 'Finder'
  : navigator.platform.startsWith('Win') ? 'エクスプローラー' : 'ファイルマネージャー'

export function filePathActions(path: string, report: (error: unknown) => void, copy?: CopyText, copyFromRow = true): MenuItem[] {
  return [
    copyMenuItem(path, '相対パス', copy, copyFromRow),
    { label: '外部エディタで開く', icon: 'external', action: () => api.external('editor', path).catch(report) },
    { label: fileManager + 'で開く', icon: 'folder', action: () => api.external('reveal', path).catch(report) },
  ]
}
