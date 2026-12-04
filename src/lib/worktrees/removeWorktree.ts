import type { Snapshot, Worktree } from '../api'

/** Why Git refuses to remove this worktree, or undefined when it can be removed. */
export function worktreeRemovalBlocked(tree: Worktree) {
  if (tree.bare) return 'ベアリポジトリは削除できません'
  if (tree.locked) return 'ロックされたワークツリーは削除できません'
  if (tree.prunable) return 'フォルダが見つからないワークツリーです'
  return undefined
}

export function worktreeRemovalState(snapshot: Snapshot, tree: Worktree | undefined) {
  if (!tree || tree.path === snapshot.root || tree.path === snapshot.worktrees[0]?.path) return 'hidden'
  return worktreeRemovalBlocked(tree) ? 'disabled' : 'enabled'
}
