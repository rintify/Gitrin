import type { Selection, Snapshot, Worktree } from '../api'

export type GraphTarget = Extract<Selection, { kind: 'branch' }> | { kind: 'worktree'; path: string }
export type GraphWorktree = Worktree & { head: string }
export type GraphLocation = (Extract<Selection, { kind: 'commit' }> | { kind: 'head' }) & { stamp: number }

export function graphWorktrees(snapshot: Pick<Snapshot, 'root' | 'head' | 'worktrees'>): GraphWorktree[] {
  return snapshot.worktrees.flatMap(tree => {
    const head = tree.path === snapshot.root ? snapshot.head : tree.head
    return !tree.bare && !tree.prunable && head && !/^0+$/.test(head) ? [{ ...tree, head }] : []
  })
}

export function extraWorktreeHeads(worktrees: GraphWorktree[], snapshot: Pick<Snapshot, 'head' | 'branches' | 'mergeHeads'>): string[] {
  const branchHeads = new Set([snapshot.head, ...snapshot.branches.map(branch => branch.oid), ...snapshot.mergeHeads])
  return [...new Set(worktrees.map(tree => tree.head).filter(oid => !branchHeads.has(oid)))].sort()
}
