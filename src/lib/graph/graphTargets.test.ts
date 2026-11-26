import assert from 'node:assert/strict'
import test from 'node:test'
import type { Branch, Worktree } from '../api.ts'
import { extraWorktreeHeads, graphWorktrees } from './graphTargets.ts'

test('worktree targets retain individual paths and add detached commits as graph roots', () => {
  const branchHead = 'a'.repeat(40)
  const detachedHead = 'b'.repeat(40)
  const tree = (path: string, head: string | null, properties?: Partial<Worktree>): Worktree => ({
    path, head, branch: null, bare: false, prunable: false, locked: false, ...properties,
  })
  const snapshot = {
    root: '/repo', head: branchHead,
    branches: [{ oid: branchHead, reference: 'refs/heads/main' }] as Branch[],
    mergeHeads: [], worktrees: [
      tree('/repo', null), tree('/one/tree', detachedHead), tree('/two/tree', detachedHead, { locked: true }),
      tree('/branch', branchHead), tree('/bare', null, { bare: true }),
      tree('/prunable', detachedHead, { prunable: true }), tree('/unborn', '0'.repeat(40)),
    ],
  }
  const targets = graphWorktrees(snapshot)
  assert.deepEqual(targets.map(({ path, head }) => [path, head]), [
    ['/repo', branchHead], ['/one/tree', detachedHead], ['/two/tree', detachedHead], ['/branch', branchHead],
  ])
  assert.deepEqual(extraWorktreeHeads(targets, snapshot), [detachedHead])
})
