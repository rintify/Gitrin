import { binaryHeader, hunkRange, submoduleCommit } from './diff.ts'

interface FileStatus {
  label: string
  icon: string
  tone?: 'add' | 'remove'
  detail?: string
  path?: { name: string; directory: string }
}

const fileModes: Record<string, string> = {
  '100644': '通常ファイル',
  '100755': '実行可能ファイル',
  '120000': 'シンボリックリンク',
  '160000': 'サブモジュール',
}

const pathLabels: Record<string, { label: string; icon: string }> = {
  'rename from': { label: '移動・名前変更元', icon: 'move' },
  'rename to': { label: '移動・名前変更先', icon: 'move' },
  'copy from': { label: 'コピー元', icon: 'copy' },
  'copy to': { label: 'コピー先', icon: 'copy' },
}

function displayPath(text: string) {
  // Git quotes paths with special characters, and can encode UTF-8 bytes as octal.
  const path = text.startsWith('"') && text.endsWith('"')
    ? text.slice(1, -1).replace(/(?:\\[0-7]{3})+|\\["\\]/g, escaped => {
      if (escaped.length === 2) return escaped[1]
      const bytes = escaped.slice(1).split('\\').map(byte => parseInt(byte, 8))
      return new TextDecoder().decode(Uint8Array.from(bytes))
    })
    : text
  const separator = path.lastIndexOf('/')
  return { name: path.slice(separator + 1), directory: path.slice(0, separator + 1) }
}

export function fileStatus(text: string): FileStatus {
  const mode = /^(new file|deleted file|old|new) mode ([0-7]{6})$/.exec(text)
  if (mode) {
    const [, kind, value] = mode
    const detail = fileModes[value] ?? value
    if (kind === 'new file') {
      return { label: '新規ファイル', icon: 'plus', tone: 'add', detail: value === '100644' ? undefined : detail }
    }
    if (kind === 'deleted file') {
      return { label: 'ファイルを削除', icon: 'minus', tone: 'remove', detail: value === '100644' ? undefined : detail }
    }
    return { label: kind === 'old' ? 'ファイル属性（変更前）' : 'ファイル属性（変更後）', icon: 'settings', detail }
  }
  const location = /^((?:rename|copy) (?:from|to)) (.+)$/.exec(text)
  if (location) return { ...pathLabels[location[1]], path: displayPath(location[2]) }

  const similarity = /^(similarity|dissimilarity) index (\d+%)$/.exec(text)
  if (similarity) {
    return { label: similarity[1] === 'similarity' ? '内容の一致率' : '内容の変更率', icon: 'compare', detail: similarity[2] }
  }
  if (binaryHeader.test(text)) {
    return { label: 'バイナリファイル', icon: 'file', detail: '内容の差分はテキスト表示できません' }
  }
  const unmerged = /^\* Unmerged path (.+)$/.exec(text)
  if (unmerged) return { label: '未解決の競合', icon: 'alert', path: displayPath(unmerged[1]) }

  return { label: 'Git の差分情報', icon: 'file', detail: text }
}

function lineRange(start: string, count: string) {
  return Number(count) === 1 ? start : start + '–' + (Number(start) + Number(count) - 1)
}

export function hunkHeading(text: string) {
  const [prefix, oldStart, oldCount = '1', newStart, newCount = '1'] = hunkRange.exec(text)!
  const before = lineRange(oldStart, oldCount)
  const after = lineRange(newStart, newCount)
  const label = oldCount === '0' ? '追加 ' + after + ' 行'
    : newCount === '0' ? '削除 ' + before + ' 行'
      : '変更前 ' + before + ' 行 → 変更後 ' + after + ' 行'
  return { label, section: text.slice(prefix.length).trim() }
}

export function submoduleReference(text: string) {
  const [, , commit, dirty] = submoduleCommit.exec(text)!
  return '参照コミット ' + commit + (dirty ? '（未コミットの変更あり）' : '')
}
