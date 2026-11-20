import { test } from 'node:test'
import assert from 'node:assert/strict'
import { editedResolutionPaths, isEmptyPick } from './conflictState.ts'

const change = (path: string, staged: string, unstaged: string, conflict = false) =>
  ({ path, staged, unstaged, conflict, oldPath: null, submodule: false, conflictStages: 0 })

test('only resolved files edited after staging need a continuation warning', () => {
  const changes = [
    change('externally edited', 'M', 'M'), change('deleted again', '.', 'D'), change('fully staged', 'M', '.'),
    change('unresolved', 'U', 'U', true), change('other', '.', '?'),
  ]
  const resolvedConflicts = ['externally edited', 'deleted again', 'fully staged', 'unresolved']
  assert.deepEqual([...editedResolutionPaths({ changes, resolvedConflicts, operation: 'merge' })], ['externally edited', 'deleted again'])
})

test('offer empty skip for picks and reverts only after all conflicts are resolved', () => {
  for (const operation of ['cherry-pick', 'revert', 'merge', 'stash', 'rebase', null]) {
    const state = { operation, resolvedConflicts: ['resolved'], changes: [change('untracked', '.', '?')] }
    assert.equal(isEmptyPick(state), operation === 'cherry-pick' || operation === 'revert')
    assert.equal(isEmptyPick({ ...state, changes: [change('resolved', 'M', '.')] }), false)
    assert.equal(isEmptyPick({ ...state, changes: [change('unresolved', 'U', 'U', true)] }), false)
  }
})
