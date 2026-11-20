import type { Snapshot } from '../api'

type ConflictState = Pick<Snapshot, 'changes' | 'resolvedConflicts' | 'operation'>

export function editedResolutionPaths(state: ConflictState | null) {
  const resolved = new Set(state?.resolvedConflicts)
  return new Set(state?.changes.filter(file => resolved.has(file.path) && !file.conflict && file.unstaged !== '.').map(file => file.path))
}

export function isEmptyPick(state: ConflictState | null) {
  return (state?.operation === 'cherry-pick' || state?.operation === 'revert')
    && state.changes.every(file => !file.conflict && file.staged === '.')
}
