import type { Snapshot, Worktree } from '../api'

export function worktreeRemovalState(snapshot: Snapshot, tree: Worktree | undefined) {
  if (!tree || tree.path === snapshot.root || tree.path === snapshot.worktrees[0]?.path) return 'hidden'
  return tree.bare || tree.locked || tree.prunable ? 'disabled' : 'enabled'
}
