import assert from 'node:assert/strict'
import test from 'node:test'
import { filterByText } from './textFilter.ts'

test('filterByText keeps every item for a blank query and matches case-insensitively', () => {
  const items = ['/Repos/Alpha/.git', '/repos/beta/.git']
  assert.equal(filterByText(items, '  ', path => path), items)
  assert.deepEqual(filterByText(items, ' ALPHA ', path => path), ['/Repos/Alpha/.git'])
  assert.deepEqual(filterByText(items, 'gamma', path => path), [])
})
