import * as api from '../api'
import type { Action } from '../api'
import { askConfirm } from '../ui/dialog'
import { changeInDirectory, sameChangePath } from './changeScope'

export async function confirmDiscard(
  root: string,
  action: Extract<Action, { kind: 'discard_all' }>,
  isCurrentWorktree: () => boolean,
) {
  const { directory, path } = action
  let updated = false
  for (let current = await api.snapshot(); current?.root === root; current = await api.snapshot()) {
    if ((path || directory) && (current.head !== action.head || current.branch !== action.branch)) {
      throw new Error('コミットまたはブランチが変わりました\nChanges で破棄する対象を選び直してください')
    }
    const changes = path ? current.changes.filter(file => sameChangePath(file.path, path))
      : directory ? current.changes.filter(file => changeInDirectory(file, directory, false)) : current.changes
    const count = changes.length
    if (!count && (path || directory || !current.operation)) return
    const title = path
      ? `${path}\n変更を破棄しますか？`
      : directory
      ? `${directory}\n${count} 件の変更を破棄しますか？`
      : current.operation
      ? `${current.operation} を中止してすべての変更を破棄しますか？\n中止で復元される未コミットの変更も破棄します`
      : `${count} 件の変更をすべて破棄しますか？`
    const message = (updated ? '対象が更新されました\n' : '') + title +
      '\n作業ファイルとステージを戻し、新規ファイルをゴミ箱に移します\nサブモジュール内の作業は保持します' +
      ((path || directory) && current.operation ? '\n進行中の Git 操作は続行できます' : '') +
      (directory && changes.some(file => !changeInDirectory(file, directory, true))
        ? '\n移動したファイルはこのフォルダの外にある元の場所に戻ることがあります' : '')
    if (!await askConfirm(message) || !isCurrentWorktree()) return
    const result = await api.operation({
      kind: 'discard_all', head: current.head, branch: current.branch, expected_changes: current.changeVersion, directory, path,
    })
    if (result.outcome.kind !== 'discard_changed') return result
    updated = true
  }
}
