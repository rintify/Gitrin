import assert from 'node:assert/strict'
import test from 'node:test'
import { buildFileTree, fileTreeRows, fileTreeLayout, visibleFileTreeRows } from './fileTree.ts'

const paths = ['root.txt', 'src/a.ts', 'src/deep/nested/b.ts', 'src/deep/nested/c.ts', 'docs/guides/start.md']
const tree = buildFileTree(paths, path => path)
const layout = (width: number) => fileTreeRows(tree, width).map(({ kind, label, depth }) => [kind, label, depth])

test('shared directories are grouped, compacted through single-child folders, and split at branches', () => {
  assert.deepEqual(layout(80), [
    ['file', 'root.txt', 0],
    ['directory', 'src', 0],
    ['file', 'a.ts', 1],
    ['directory', 'deep/nested', 1],
    ['file', 'b.ts', 2],
    ['file', 'c.ts', 2],
    ['file', 'docs/guides/start.md', 0],
  ])
})

test('only levels within 38.2% of the list width are expanded', () => {
  assert.deepEqual(layout(52), [
    ['file', 'root.txt', 0],
    ['directory', 'src', 0],
    ['file', 'a.ts', 1],
    ['file', 'deep/nested/b.ts', 1],
    ['file', 'deep/nested/c.ts', 1],
    ['file', 'docs/guides/start.md', 0],
  ])
  assert.deepEqual(layout(53), layout(80))
  assert.deepEqual(layout(26), paths.map(path => ['file', path, 0]))
})

test('a compact directory keeps the full path for its children and guide', () => {
  const files = ['src/lib/ui/button.ts', 'src/lib/ui/input.ts', 'src/lib/utils/index.ts']
  const rows = fileTreeRows(buildFileTree(files, path => path), 53)
  assert.deepEqual(rows.map(({ label, path, parentPath }) => [label, path, parentPath]), [
    ['src/lib', 'src/lib/', ''],
    ['ui', 'src/lib/ui/', 'src/lib/'],
    ['button.ts', 'src/lib/ui/button.ts', 'src/lib/ui/'],
    ['input.ts', 'src/lib/ui/input.ts', 'src/lib/ui/'],
    ['utils/index.ts', 'src/lib/utils/index.ts', 'src/lib/'],
  ])
})

test('entries sharing a path keep their own file data', () => {
  const files = [{ path: 'src/a.ts', kind: 'D' }, { path: 'src/a.ts', kind: '?' }]
  const rows = fileTreeRows(buildFileTree(files, file => file.path), 100)
  assert.deepEqual(rows.flatMap(row => row.kind === 'file' ? [row.file] : []), files)
})

test('renders a bounded window from a tree of 50,000 files, with exact scroll offsets', () => {
  const paths = Array.from({ length: 50_000 }, (_, index) => 'src/file-' + index)
  const rows = fileTreeRows(buildFileTree(paths, path => path), 250)
  const layout = fileTreeLayout(rows, path => path)
  const expectedTop = 24 + 40_000 * 28
  assert.equal(layout.height, 24 + 50_000 * 28)
  assert.equal(layout.files.get('file:src/file-40000')?.top, expectedTop)
  const window = visibleFileTreeRows(layout, expectedTop, 600)
  assert.ok(window.length < 40)
  assert.ok(window.some(row => row.key === 'file:src/file-40000'))
  assert.equal(visibleFileTreeRows(layout, layout.height - 600, 600).at(-1)?.bottom, layout.height)
})
